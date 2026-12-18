//! Offline stdio probe for the fixed repository Java worker; not linked into MoreCore.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread;
use std::time::{Duration, Instant};

mod owned_worker_batch;
use owned_worker_batch::{run_worker, worker_command};

fn transcript(java: &Path, classes: &Path, frames: &[u8], success: bool, expect: &str) {
    let (ok, stdout) = run_worker(java, classes, frames, Duration::from_secs(8), false)
        .expect("worker I/O")
        .expect("normal fixture timed out");
    assert_eq!(ok, success);
    let normalized = String::from_utf8(stdout).unwrap().replace("\r\n", "\n");
    assert_eq!(normalized, expect);
}

/// Decode only the fixed owned event reply. The downstream fixture must
/// not act on a state error, a different opcode, or a partial frame.
fn apply_owned_chat_reply(frame: &str, deliveries: &mut usize) -> Result<(), &'static str> {
    match frame {
        "OK CHAT delivered" => *deliveries += 1,
        "OK CHAT cancelled" => {}
        _ => return Err("not an owned chat outcome"),
    }
    Ok(())
}

fn chat_reply_handoff(java: &Path, classes: &Path) {
    let (ok, output) = run_worker(
        java,
        classes,
        b"HELLO J0-1\nLOAD\nENABLE\nEVENT join\nCHAT allow\nCHAT cancel\nCHAT allow\nDISABLE\nSTOP\n",
        Duration::from_secs(8),
        false,
    )
    .expect("worker I/O")
    .expect("normal fixture timed out");
    assert!(ok);
    let output = String::from_utf8(output).unwrap();
    let replies: Vec<_> = output.lines().collect();
    assert_eq!(replies.len(), 9);
    assert_eq!(
        &replies[..4],
        ["OK READY", "OK LOAD", "OK ENABLE", "OK EVENT join"]
    );
    assert_eq!(&replies[7..], ["OK DISABLE", "OK STOP"]);
    let mut deliveries = 0;
    for (&reply, expected) in replies[4..7].iter().zip([1, 1, 2]) {
        apply_owned_chat_reply(reply, &mut deliveries).unwrap();
        assert_eq!(deliveries, expected);
    }
    for bad in ["ERR STATE", "OK EVENT chat", "OK CHAT", "OK CHAT delivered extra"] {
        assert!(apply_owned_chat_reply(bad, &mut deliveries).is_err());
    }
    assert_eq!(deliveries, 2);
    println!(
        "J0 owned chat reply handoff: Rust applies two deliveries, no cancellation or unrelated response"
    );
}

fn interactive_chat_reply(
    java: &Path,
    classes: &Path,
    timeout: Duration,
    fixture_flag: Option<&str>,
) -> Result<(Option<usize>, bool), String> {
    let mut command = worker_command(java, classes, false);
    if let Some(flag) = fixture_flag {
        command.arg(flag);
    }
    let mut worker = command.spawn().map_err(|e| e.to_string())?;
    let mut stdin = worker.stdin.take().expect("piped stdin");
    let mut stdout = BufReader::new(worker.stdout.take().expect("piped stdout"));
    #[derive(Clone, Copy)]
    enum PipeFailure {
        Reply,
        Stderr,
    }
    let (pipe_failure, observed_failure) = mpsc::channel();
    let stderr_failure = pipe_failure.clone();
    let mut stderr = worker.stderr.take().expect("piped stderr");
    let err_reader = thread::spawn(move || {
        // A single diagnostic byte makes this owned protocol invalid. Do not
        // wait for its writer to exit or retain unneeded output.
        let result = stderr.read(&mut [0_u8; 1]);
        if !matches!(result, Ok(0)) {
            let _ = stderr_failure.send(PipeFailure::Stderr);
        }
        result
    });
    let ready = Arc::new(AtomicBool::new(false));
    let observed_ready = Arc::clone(&ready);
    let requests = thread::spawn(move || {
        let result = (|| -> Result<usize, String> {
            let mut replies = |request: &str| -> Result<String, String> {
                // Send a new request only after consuming exactly one complete reply.
                writeln!(stdin, "{request}")
                    .and_then(|_| stdin.flush())
                    .map_err(|e| e.to_string())?;
                let mut line = Vec::new();
                (&mut stdout)
                    .take(257)
                    .read_until(b'\n', &mut line)
                    .map_err(|e| e.to_string())?;
                if line.len() > 256 || line.pop() != Some(b'\n') {
                    return Err("missing/oversized owned reply".into());
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                String::from_utf8(line).map_err(|e| e.to_string())
            };
            for (request, expected) in [
                ("HELLO J0-1", "OK READY"),
                ("LOAD", "OK LOAD"),
                ("ENABLE", "OK ENABLE"),
                ("EVENT join", "OK EVENT join"),
            ] {
                if replies(request)? != expected {
                    return Err(format!("invalid reply to {request}"));
                }
                if request == "HELLO J0-1" {
                    observed_ready.store(true, Ordering::Relaxed);
                }
            }
            let mut deliveries = 0;
            for (request, expected) in [("CHAT allow", 1), ("CHAT cancel", 1), ("CHAT allow", 2)] {
                apply_owned_chat_reply(&replies(request)?, &mut deliveries)?;
                if deliveries != expected {
                    return Err("unexpected fixture delivery count".into());
                }
            }
            if replies("DISABLE")? != "OK DISABLE" || replies("STOP")? != "OK STOP" {
                return Err("invalid owned shutdown reply".into());
            }
            // The worker must exit after its terminal reply without trailing frames.
            let mut extra = [0; 1];
            if stdout.read(&mut extra).map_err(|e| e.to_string())? != 0 {
                return Err("trailing owned reply".into());
            }
            Ok(deliveries)
        })();
        if result.is_err() {
            let _ = pipe_failure.send(PipeFailure::Reply);
        }
        result
    });
    let mut early_failure = None;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match worker.try_wait() {
            Ok(Some(status)) => break Ok(Some(status)),
            Ok(None) => {
                if let Ok(failure) = observed_failure.try_recv() {
                    early_failure = Some(failure);
                    break Ok(None);
                }
                if Instant::now() >= deadline {
                    break Ok(None);
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => break Err(error.to_string()),
        }
    };
    if !matches!(status, Ok(Some(_))) {
        let _ = worker.kill();
        worker.wait().map_err(|e| e.to_string())?;
    }
    let replies = requests
        .join()
        .map_err(|_| "worker reply thread failed".to_owned())?;
    let stderr = err_reader
        .join()
        .map_err(|_| "worker stderr thread failed".to_owned())?;
    let status = status?;
    if !matches!(stderr, Ok(0)) {
        return Err("interactive worker emitted unexpected stderr".into());
    }
    if matches!(early_failure, Some(PipeFailure::Reply)) {
        // The reply was already invalid. Killing the worker is cleanup, not
        // a transport timeout or a worker-reported exit failure.
        return Err(replies
            .err()
            .unwrap_or_else(|| "missing owned reply error".into()));
    }
    if status.as_ref().is_some_and(|s| !s.success()) {
        return Err("interactive worker stopped with unexpected output or status".into());
    }
    let deliveries = if status.is_some() { Some(replies?) } else { None };
    Ok((deliveries, ready.load(Ordering::Relaxed)))
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let java = args.next().expect("trusted JDK java path");
    let classes = args.next().expect("directory of trusted fixture class files");
    assert!(args.next().is_none());
    let (java, classes) = (
        Path::new(&java).canonicalize().unwrap(),
        Path::new(&classes).canonicalize().unwrap(),
    );
    transcript(
        &java, &classes,
        b"ENABLE\nHELLO J0-1\nCOMMAND ping\nLOAD\nLOAD\nTICK\nENABLE\nENABLE\nCOMMAND ping\nSCHEDULE 2\nSCHEDULE 2\nTICK\nTICK\nTICK\nTRACE\nDISABLE\nDISABLE\nCOMMAND ping\nTRACE\nSTOP\n",
        true,
        "ERR STATE\nOK READY\nERR STATE\nOK LOAD\nERR STATE\nERR STATE\nOK ENABLE\nERR STATE\nOK COMMAND pong\nOK SCHEDULE\nERR PENDING\nOK TICK idle\nOK TICK callback\nOK TICK idle\nOK TRACE 1 1 1 1 0\nOK DISABLE\nERR STATE\nERR STATE\nOK TRACE 1 1 1 1 1\nOK STOP\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nTRACE\nLOAD\nENABLE\nSCHEDULE 2\nDISABLE\nTICK\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK TRACE 0 0 0 0 0\nOK LOAD\nOK ENABLE\nOK SCHEDULE\nOK DISABLE\nERR STATE\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nCOMMAND other\nTRACE\nSTOP\n",
        true,
        "OK READY\nERR OPCODE\nOK TRACE 0 0 0 0 0\nOK STOP\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\n",
        false,
        "OK READY\nOK LOAD\nOK ENABLE\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nCOMMAND ping\nSCHEDULE 2\nCOMMAND fail\nTICK\nCOMMAND ping\nDISABLE\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nOK COMMAND pong\nOK SCHEDULE\nERR CALLBACK\nERR STATE\nERR STATE\nERR STATE\nOK TRACE 1 1 1 0 1\nOK STOP\n",
    );
    println!("J0 owned callback failure: pending callback cancelled, disable ran once and worker stopped");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nCANCEL\nSCHEDULE repeat\nTICK\nTICK\nTICK\nTICK\nTICK\nCANCEL\nTICK\nSCHEDULE 2\nTICK\nTICK\nTRACE\nDISABLE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nERR EMPTY\nOK SCHEDULE\nOK TICK idle\nOK TICK callback\nOK TICK idle\nOK TICK idle\nOK TICK callback\nOK CANCEL\nOK TICK idle\nOK SCHEDULE\nOK TICK idle\nOK TICK callback\nOK TRACE 1 1 0 3 0\nOK DISABLE\nOK STOP\n",
    );
    println!("J0 owned scheduler: repeated at ticks 2 and 5, cancelled, one-shot resumed");
    transcript(
        &java, &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nSCHEDULE task 32\nSCHEDULE task 31\nSCHEDULE task 32\nSCHEDULE task 33\nCANCEL task 33\nTICK\nTICK\nSCHEDULE task 32\nCANCEL task 31\nTICK\nTICK\nTICK\nTRACE\nDISABLE\nSTOP\n",
        true,
        concat!(
            "OK READY\nOK LOAD\nOK ENABLE\nOK SCHEDULE 32\nOK SCHEDULE 31\nERR PENDING\nERR CAPACITY\n",
            "ERR EMPTY\nOK TICK idle\nOK TICK 32 31\nOK SCHEDULE 32\nOK CANCEL 31\nOK TICK idle\n",
            "OK TICK 32\nOK TICK idle\nOK TRACE 1 1 0 3 0\nOK DISABLE\nOK STOP\n"
        ),
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nSCHEDULE task 33\nSCHEDULE task 32\nTICK\nTICK\nTICK\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nOK SCHEDULE 33\nOK SCHEDULE 32\nOK TICK idle\nERR CALLBACK\nERR STATE\nOK TRACE 1 1 0 1 1\nOK STOP\n",
    );
    println!(
        "J0 owned scheduler: concurrent IDs bounded and ordered; selective cancellation and failure revoke safely"
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nTICK batch 2\nLOAD\nENABLE\nSCHEDULE task 32\nSCHEDULE task 31\nTICK batch 4\nTICK batch 8\nTICK batch 2\nTRACE\nDISABLE\nSTOP\n",
        true,
        "OK READY\nERR STATE\nOK LOAD\nOK ENABLE\nOK SCHEDULE 32\nOK SCHEDULE 31\nOK BATCH idle|32 31|idle|idle\nERR OPCODE\nOK BATCH 31|idle\nOK TRACE 1 1 0 3 0\nOK DISABLE\nOK STOP\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nSCHEDULE task 33\nSCHEDULE task 32\nTICK batch 4\nTICK batch 2\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nOK SCHEDULE 33\nOK SCHEDULE 32\nERR CALLBACK\nERR STATE\nOK TRACE 1 1 0 1 1\nOK STOP\n",
    );
    println!("J0 owned tick batch: per-tick ordering preserved and failure stops the batch");

    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD fail\nENABLE\nCOMMAND ping\nSCHEDULE 2\nLOAD\nDISABLE\nTRACE\nSTOP\n",
        true,
        "OK READY\nERR CALLBACK\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nOK TRACE 1 0 0 0 0\nOK STOP\n",
    );
    println!("J0 owned load failure: never enabled, never disabled, no commands or scheduled work");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nCOMMAND ping\nSCHEDULE 2\nDISABLE\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nERR STATE\nERR STATE\nERR STATE\nOK TRACE 1 0 0 0 0\nOK STOP\n",
    );
    println!("J0 owned staged shutdown: loaded fixture stopped cleanly without enabling or disabling");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nSCHEDULE repeat\nTICK\nDISABLE fail\nTICK\nENABLE\nDISABLE\nCOMMAND ping\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nOK SCHEDULE\nOK TICK idle\nERR CALLBACK\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    println!("J0 owned disable failure: teardown attempted once, repeating work revoked, clean stop");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE fail\nSCHEDULE 2\nCOMMAND ping\nTICK\nENABLE\nDISABLE\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nERR CALLBACK\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    println!("J0 owned enable failure: partial activation cleaned up once, no commands or scheduled work");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nCOMPLETE p\nLOAD\nCOMPLETE pi\nENABLE\nCOMPLETE\nCOMPLETE p\nCOMPLETE pi\nCOMPLETE x\nCOMMAND ping\nDISABLE\nCOMPLETE p\nTRACE\nSTOP\n",
        true,
        "OK READY\nERR STATE\nOK LOAD\nERR STATE\nOK ENABLE\nOK COMPLETE ping\nOK COMPLETE ping\nOK COMPLETE ping\nOK COMPLETE\nOK COMMAND pong\nOK DISABLE\nERR STATE\nOK TRACE 1 1 1 0 1\nOK STOP\n",
    );
    println!("J0 owned completion: fixed prefix matches only while enabled, never executes a command");
    transcript(
        &java,
        &classes,
        b"REGISTERED\nHELLO J0-1\nREGISTERED\nLOAD\nREGISTERED\nENABLE\nREGISTERED\nCOMMAND ping\nDISABLE fail\nREGISTERED\nCOMPLETE p\nSTOP\n",
        true,
        "ERR STATE\nOK READY\nOK REGISTERED\nOK LOAD\nOK REGISTERED\nOK ENABLE\nOK REGISTERED ping\nOK COMMAND pong\nERR CALLBACK\nOK REGISTERED\nERR STATE\nOK STOP\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE fail\nREGISTERED\nCOMMAND ping\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nERR CALLBACK\nOK REGISTERED\nERR STATE\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    println!(
        "J0 owned registry: fixed command registered on enable, revoked on activation or teardown failure"
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nSCHEDULE repeat-fail\nTICK\nTRACE\nTICK\nTICK\nTICK\nTICK\nCOMMAND ping\nSCHEDULE 2\nDISABLE\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nOK SCHEDULE\nOK TICK idle\nOK TRACE 1 1 0 0 0\nERR CALLBACK\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nOK TRACE 1 1 0 1 1\nOK STOP\n",
    );
    println!("J0 owned scheduler failure: callback attempted once, no repeat, teardown completed");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nEVENT join\nENABLE\nEVENT chat\nEVENT join\nEVENT join\nEVENT chat\nEVENT quit\nEVENT quit\nEVENT chat\nEVENT join\nDISABLE\nEVENT quit\nEVENT chat\nEVENTS\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nERR STATE\nOK ENABLE\nERR STATE\nOK EVENT join\nERR STATE\nOK EVENT chat\nOK EVENT quit\nERR STATE\nERR STATE\nOK EVENT join\nOK DISABLE\nERR STATE\nERR STATE\nOK EVENTS 2 1 1\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    println!("J0 owned events: ordered join/chat/quit, no callbacks outside enabled participant lifetime");
    transcript(
        &java,
        &classes,
        b"CHATTRACE\nHELLO J0-1\nLOAD\nENABLE\nCHAT cancel\nEVENT join\nCHAT allow\nCHAT cancel\nCHAT arbitrary\nCHAT allow\nEVENT quit\nCHAT allow\nDISABLE\nCHAT cancel\nCHATTRACE\nTRACE\nSTOP\n",
        true,
        "ERR STATE\nOK READY\nOK LOAD\nOK ENABLE\nERR STATE\nOK EVENT join\nOK CHAT delivered\nOK CHAT cancelled\nERR OPCODE\nOK CHAT delivered\nOK EVENT quit\nERR STATE\nOK DISABLE\nERR STATE\nOK CHATTRACE 3 2\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    println!(
        "J0 owned cancelable chat: fixture monitor saw all three callbacks; two reached the downstream effect"
    );
    chat_reply_handoff(&java, &classes);
    assert_eq!(
        interactive_chat_reply(&java, &classes, Duration::from_secs(8), None).unwrap(),
        (Some(2), true)
    );
    println!("J0 interactive owned worker: one request/reply at a time, two deliveries, no trailing frames");
    assert_eq!(
        interactive_chat_reply(
            &java,
            &classes,
            Duration::from_secs(2),
            Some("--fixture-hang-after-ready")
        )
        .unwrap(),
        (None, true)
    );
    println!("J0 interactive owned deadline: READY received, unanswered LOAD timed out and worker reaped");
    for (flag, expected) in [
        ("--fixture-oversized-ready", "missing/oversized owned reply"),
        (
            "--fixture-oversized-ready-then-hang",
            "missing/oversized owned reply",
        ),
        ("--fixture-extra-after-stop", "trailing owned reply"),
    ] {
        let result = interactive_chat_reply(&java, &classes, Duration::from_secs(8), Some(flag));
        assert_eq!(result.unwrap_err(), expected);
    }
    println!("J0 interactive owned framing: oversized READY and stale delivery after STOP rejected");
    let stderr_started = Instant::now();
    let stderr_reply = interactive_chat_reply(
        &java,
        &classes,
        Duration::from_secs(30),
        Some("--fixture-stderr-then-hang"),
    );
    assert_eq!(
        stderr_reply.unwrap_err(),
        "interactive worker emitted unexpected stderr"
    );
    assert!(
        stderr_started.elapsed() < Duration::from_secs(15),
        "stderr rejection waited for worker deadline"
    );
    println!("J0 interactive owned stderr: first byte rejects and reaps a stalled worker");

    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nMESSAGE greet\nEVENT join\nMESSAGE arbitrary\nMESSAGE greet\nEVENT quit\nMESSAGE greet\nDISABLE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nERR STATE\nOK EVENT join\nERR OPCODE\nOK MESSAGE Привет, игрок! 🌍\nOK EVENT quit\nERR STATE\nOK DISABLE\nOK STOP\n",
    );
    println!("J0 owned message: fixed UTF-8 text reaches only an active fixture participant");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nEVENT join\nSCHEDULE repeat\nTICK\nEVENT chat-fail\nEVENT chat\nEVENT quit\nMESSAGE greet\nTICK\nDISABLE\nEVENTS\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nOK SCHEDULE\nOK TICK idle\nERR CALLBACK\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nERR STATE\nOK EVENTS 1 1 0\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    println!("J0 owned event failure: listener, message route and pending task revoked before teardown");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOG info\nLOAD\nENABLE\nLOG info\nLOG warning\nLOG arbitrary\nDISABLE\nLOG warning\nLOGTRACE\nSTOP\n",
        true,
        "OK READY\nERR STATE\nOK LOAD\nOK ENABLE\nOK LOG\nOK LOG\nERR OPCODE\nOK DISABLE\nERR STATE\nOK LOGTRACE 1 1\nOK STOP\n",
    );
    println!("J0 owned logger: fixed INFO/WARNING captured privately without contaminating the wire");
    transcript(&java, &classes, b"HELLO J0-1\n\xff\n", false, "OK READY\n");
    let mut oversized = b"HELLO J0-1\n".to_vec();
    oversized.extend_from_slice(&[b'X'; 65]);
    oversized.push(b'\n');
    transcript(&java, &classes, &oversized, false, "OK READY\n");
    assert!(
        run_worker(&java, &classes, b"", Duration::from_millis(400), true)
            .unwrap()
            .is_none()
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nSESSION join 2\nSESSION join 1\nEVENT join\nSESSION chat 1\nSESSION quit 1\nSESSION join 1\nSESSION join 2\nSESSION chat 1\nSESSION quit 1\nEVENT chat\nSESSION chat 2\nEVENTS\nDISABLE\nSESSION chat 2\nSTOP\n",
        true,
        concat!(
            "OK READY\nOK LOAD\nOK ENABLE\nERR SESSION\nOK SESSION join 1\nERR STATE\n",
            "OK SESSION chat 1\nOK SESSION quit 1\nERR SESSION\nOK SESSION join 2\n",
            "ERR SESSION\nERR SESSION\nERR STATE\nOK SESSION chat 2\n",
            "OK EVENTS 2 2 1\nOK DISABLE\nERR STATE\nOK STOP\n"
        ),
    );
    println!("J0 owned session generation: stale reconnect requests and mixed paths refused");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nSESSION decide-chat 1 allow\nSESSION join 1\nSESSION decide-chat 1 cancel\nSESSION quit 1\nSESSION join 2\nSESSION decide-chat 1 allow\nSESSION decide-chat 2 allow\nSESSION quit 2\nEVENT join\nSESSION decide-chat 2 cancel\nEVENT quit\nDISABLE\nSESSION decide-chat 2 cancel\nCHATTRACE\nSTOP\n",
        true,
        concat!(
            "OK READY\nOK LOAD\nOK ENABLE\nERR SESSION\nOK SESSION join 1\nOK SESSION CHAT 1 cancelled\n",
            "OK SESSION quit 1\nOK SESSION join 2\nERR SESSION\nOK SESSION CHAT 2 delivered\n",
            "OK SESSION quit 2\nOK EVENT join\nERR STATE\nOK EVENT quit\nOK DISABLE\nERR STATE\n",
            "OK CHATTRACE 2 1\nOK STOP\n"
        ),
    );
    println!("J0 owned session chat decision: stale clients refused; cancel and delivery scoped to generation");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE aliases\nREGISTERED\nCOMPLETE p\nCOMPLETE pi\nCOMMAND peek\nCOMMAND ping\nDISABLE\nREGISTERED\nCOMMAND peek\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nOK REGISTERED peek ping\nOK COMPLETE peek ping\nOK COMPLETE ping\nOK COMMAND pong\nOK COMMAND pong\nOK DISABLE\nOK REGISTERED\nERR STATE\nOK TRACE 1 1 2 0 1\nOK STOP\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE aliases-fail\nREGISTERED\nCOMMAND peek\nTRACE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nERR CALLBACK\nOK REGISTERED\nERR STATE\nOK TRACE 1 1 0 0 1\nOK STOP\n",
    );
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nCOMMAND peek\nTRACE\nDISABLE\nSTOP\n",
        true,
        "OK READY\nOK LOAD\nOK ENABLE\nERR COMMAND\nOK TRACE 1 1 0 0 0\nOK DISABLE\nOK STOP\n",
    );
    println!("J0 owned command aliases: dispatch, completion and lifecycle revocation passed");
    transcript(
        &java,
        &classes,
        b"HELLO J0-1\nLOAD\nENABLE\nCHAT ORDER allow\nEVENT join\nCHAT ORDER allow\nCHAT ORDER cancel\nCHAT ORDER restore\nCHATTRACE\nDISABLE\nCHAT ORDER allow\nSTOP\n",
        true,
        concat!(
            "OK READY\nOK LOAD\nOK ENABLE\nERR STATE\nOK EVENT join\n",
            "OK CHAT ORDER low,normal,high,monitor-delivered\n",
            "OK CHAT ORDER low,high,monitor-cancelled\n",
            "OK CHAT ORDER low,high,monitor-delivered\n",
            "OK CHATTRACE 3 2\nOK DISABLE\nERR STATE\nOK STOP\n"
        ),
    );
    println!("J0 owned chat priorities: ordered callbacks, ignore-cancelled and final monitor passed");
    println!("J0 lifecycle fixture: callbacks, scheduler, refusal and worker deadline passed");
}
