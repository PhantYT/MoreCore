//! Only the repository-owned fixed J0LifecycleWorker is compiled for this test.
//! It is an offline Java subprocess, not a loaded Bukkit plugin or a live server.
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use morecore_server::{
    plugin_coordination::{
        BlockPlaceDecision, BlockPlaceDispatchError, ChatDecision, ChatDispatchError,
        NotificationNotAdmitted, PluginCoordination, PluginNotification,
    },
    plugin_event_interest::{EventInterest, EventKind},
    plugin_gate::{Actor, Admission},
    plugin_parking::RegionId,
};

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn guarded_owned_java_dispatch_observes_only_permitted_events() {
    let [actor, other] = [Actor(1), Actor(2)];
    let [own, remote] = [RegionId(1), RegionId(2)];
    let interest = EventInterest::default();
    let mut coordinator = PluginCoordination::default();
    let mut frames = String::from("HELLO J0-1\nLOAD\nENABLE\n");
    assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
    let ticket = coordinator.park(actor, own, &[(remote, false)]).unwrap();
    let mut append = |coordinator: &PluginCoordination, actor, notification, frame: &str| {
        coordinator.dispatch_notification(actor, ticket, &interest, notification, || frames.push_str(frame))
    };
    use PluginNotification::{Chat, Join, Quit};
    assert_eq!(
        append(&coordinator, actor, Join, "EVENT join\n"),
        Err(NotificationNotAdmitted)
    );
    interest.publish(&[EventKind::Join, EventKind::Chat]);
    assert_eq!(
        append(&coordinator, actor, Join, "EVENT join\n"),
        Err(NotificationNotAdmitted)
    );
    assert!(coordinator.parked(ticket, remote));
    assert_eq!(
        append(&coordinator, other, Join, "EVENT join\n"),
        Err(NotificationNotAdmitted)
    );
    assert_eq!(append(&coordinator, actor, Quit, "EVENT quit\n"), Ok(None));
    assert_eq!(append(&coordinator, actor, Join, "EVENT join\n"), Ok(Some(())));
    assert_eq!(append(&coordinator, actor, Chat, "EVENT chat\n"), Ok(Some(())));
    assert_eq!(coordinator.release(actor, ticket), Some(vec![remote]));
    assert_eq!(
        append(&coordinator, actor, Chat, "EVENT chat\n"),
        Err(NotificationNotAdmitted)
    );
    assert!(coordinator.resumed(ticket, remote));
    assert!(coordinator.finish_release(actor, ticket));
    frames.push_str("DISABLE\nEVENTS\nTRACE\nSTOP\n");
    assert_eq!(
        frames,
        "HELLO J0-1\nLOAD\nENABLE\nEVENT join\nEVENT chat\nDISABLE\nEVENTS\nTRACE\nSTOP\n"
    );

    assert_eq!(
        run_owned_worker(&frames),
        "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nOK EVENT chat\nOK DISABLE\nOK EVENTS 1 1 0\nOK TRACE 1 1 0 0 1\nOK STOP\n"
    );
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn guarded_owned_java_chat_uses_typed_decisions() {
    let [owner, foreign] = [Actor(1), Actor(2)];
    let [own, peer] = [RegionId(1), RegionId(2)];
    let mut coordinator = PluginCoordination::default();
    let interest = EventInterest::default();
    assert_eq!(coordinator.enter(owner), Some(Admission::Acquired));
    let ticket = coordinator.park(owner, own, &[(peer, false)]).unwrap();
    let never = || -> Result<ChatDecision, &'static str> { panic!("no callback is admitted") };
    assert_eq!(
        coordinator.before_chat(owner, ticket, &interest, never),
        Err(ChatDispatchError::NotAdmitted)
    );
    assert!(coordinator.parked(ticket, peer));
    assert_eq!(
        coordinator.before_chat(owner, ticket, &interest, never),
        Ok(ChatDecision::Deliver)
    );
    interest.publish(&[EventKind::Chat]);
    assert_eq!(
        coordinator.before_chat(foreign, ticket, &interest, never),
        Err(ChatDispatchError::NotAdmitted)
    );
    for (event, expected_frame, expected) in [
        ("cancel", "OK SESSION CHAT 1 cancelled", ChatDecision::Cancelled),
        ("allow", "OK SESSION CHAT 1 delivered", ChatDecision::Deliver),
    ] {
        let reply = coordinator.before_chat(owner, ticket, &interest, || {
            let frames = format!(
                "HELLO J0-1\nLOAD\nENABLE\nSESSION join 1\nSESSION decide-chat 1 {event}\nDISABLE\nSTOP\n"
            );
            let reply = run_owned_worker(&frames);
            let expected_reply = format!(
                "OK READY\nOK LOAD\nOK ENABLE\nOK SESSION join 1\n{expected_frame}\nOK DISABLE\nOK STOP\n"
            );
            if reply != expected_reply {
                return Err("unavailable decision");
            }
            match reply.lines().nth(4) {
                Some("OK SESSION CHAT 1 cancelled") => Ok(ChatDecision::Cancelled),
                Some("OK SESSION CHAT 1 delivered") => Ok(ChatDecision::Deliver),
                _ => Err("invalid or foreign decision"),
            }
        });
        assert_eq!(reply, Ok(expected));
    }
    assert_eq!(
        coordinator.before_chat(owner, ticket, &interest, || Err("transport")),
        Err(ChatDispatchError::Listener("transport"))
    );
    assert_eq!(coordinator.release(owner, ticket), Some(vec![peer]));
    assert_eq!(
        coordinator.before_chat(owner, ticket, &interest, never),
        Err(ChatDispatchError::NotAdmitted)
    );
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn guarded_j0_chat_adapter_correlates_reconnected_session() {
    use morecore_server::plugin_coordination::{ChatDecision, OwnedChatCase, OwnedChatGeneration};
    let owner = Actor(1);
    let mut coordinator = PluginCoordination::default();
    let interest = EventInterest::default();
    interest.publish(&[EventKind::Chat]);
    assert_eq!(coordinator.enter(owner), Some(Admission::Acquired));
    let ticket = coordinator.park(owner, RegionId(1), &[]).unwrap();
    for (case, expected_frame, expected) in [
        (
            OwnedChatCase::CancelCandidate,
            "OK SESSION CHAT 2 cancelled",
            ChatDecision::Cancelled,
        ),
        (
            OwnedChatCase::AllowCandidate,
            "OK SESSION CHAT 2 delivered",
            ChatDecision::Deliver,
        ),
    ] {
        let reply = coordinator.before_owned_j0_chat(owner, ticket, &interest, OwnedChatGeneration::Second, case, |request| {
            let frames = format!(
                "HELLO J0-1\nLOAD\nENABLE\nSESSION join 1\nSESSION quit 1\nSESSION join 2\n{request}\nDISABLE\nSTOP\n"
            );
            let reply = run_owned_worker(&frames);
            let expected_reply = format!(
                "OK READY\nOK LOAD\nOK ENABLE\nOK SESSION join 1\nOK SESSION quit 1\nOK SESSION join 2\n{expected_frame}\nOK DISABLE\nOK STOP\n"
            );
            if reply != expected_reply {
                return Err("unavailable decision");
            }
            Ok(reply.lines().nth(6).expect("exact worker transcript").to_owned())
        });
        assert_eq!(reply, Ok(expected));
    }
}

fn run_owned_worker(frames: &str) -> String {
    owned_worker_result(frames, None, Duration::from_secs(8)).expect("owned JDK fixture transaction")
}

const FRAME_CAP: usize = 256;
const BATCH_CAP: usize = 4096;
const PLACEMENT_STEPS: [(&str, &str); 7] = [
    ("HELLO J0-1", "OK READY"),
    ("LOAD", "OK LOAD"),
    ("ENABLE", "OK ENABLE"),
    ("EVENT join", "OK EVENT join"),
    ("BLOCKPLACE 43 allow", "OK BLOCKPLACE 43 proceed"),
    ("DISABLE", "OK DISABLE"),
    ("STOP", "OK STOP"),
];

enum OwnedRequests {
    Batch(String),
    StepwisePlacement,
}

fn owned_worker_result(
    frames: &str,
    fixture: Option<&str>,
    timeout: Duration,
) -> Result<String, &'static str> {
    if frames.len() > BATCH_CAP {
        return Err("owned worker input cap");
    }
    run_worker_transport(OwnedRequests::Batch(frames.to_owned()), fixture, timeout)
}

fn read_owned_frame(reader: &mut impl BufRead, line: &mut Vec<u8>) -> Result<bool, &'static str> {
    line.clear();
    match reader.take((FRAME_CAP + 1) as u64).read_until(b'\n', line) {
        Ok(0) => Ok(false),
        Ok(n) if n > FRAME_CAP || line.last() != Some(&b'\n') => Err("owned worker invalid reply frame"),
        Ok(_) => Ok(true),
        Err(_) => Err("owned worker stdout read failed"),
    }
}

fn collect_owned_replies(
    out: impl Read,
    exchange: Option<std::process::ChildStdin>,
) -> Result<String, &'static str> {
    let mut reader = BufReader::new(out);
    let mut bytes = Vec::new();
    let mut line = Vec::new();
    if let Some(mut input) = exchange {
        for (request, expected) in PLACEMENT_STEPS {
            writeln!(input, "{request}")
                .and_then(|_| input.flush())
                .map_err(|_| "owned worker input failed")?;
            if !read_owned_frame(&mut reader, &mut line)? {
                return Err("owned worker missing reply");
            }
            let content = line
                .strip_suffix(b"\r\n")
                .or_else(|| line.strip_suffix(b"\n"))
                .ok_or("owned worker invalid reply frame")?;
            let allowed_cancel = request == "BLOCKPLACE 43 allow" && content == b"OK BLOCKPLACE 43 cancelled";
            if content != expected.as_bytes() && !allowed_cancel {
                return Err("owned worker unexpected step reply");
            }
            bytes.extend_from_slice(&line);
        }
        // Terminal success is not authoritative with trailing output.
        if reader
            .read(&mut [0_u8; 1])
            .map_err(|_| "owned worker stdout read failed")?
            != 0
        {
            return Err("owned worker trailing reply");
        }
    } else {
        while read_owned_frame(&mut reader, &mut line)? {
            if bytes.len() + line.len() > BATCH_CAP {
                return Err("owned worker output cap");
            }
            bytes.extend_from_slice(&line);
        }
    }
    String::from_utf8(bytes).map_err(|_| "owned worker invalid UTF-8")
}

fn run_worker_transport(
    requests: OwnedRequests,
    fixture: Option<&str>,
    timeout: Duration,
) -> Result<String, &'static str> {
    let java = std::env::var_os("MC_OWNED_DISPATCH_JAVA").unwrap();
    let classes = std::env::var_os("MC_OWNED_DISPATCH_CLASSES").unwrap();
    let mut command = Command::new(java);
    command
        .env_clear()
        .current_dir(&classes)
        .arg("-cp")
        .arg(&classes)
        .arg("J0LifecycleWorker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(flag) = fixture {
        command.arg(flag);
    }
    let mut worker = command.spawn().map_err(|_| "owned worker spawn failed")?;
    let out = worker.stdout.take().unwrap();
    let mut err = worker.stderr.take().unwrap();
    let (failed, errors) = mpsc::channel();
    let stderr_signal = failed.clone();
    let stderr = thread::spawn(move || {
        let result = match err.read(&mut [0_u8; 1]) {
            Ok(0) => Ok(()),
            Ok(_) => Err("owned worker unexpected stderr"),
            Err(_) => Err("owned worker stderr read failed"),
        };
        if let Err(error) = result {
            let _ = stderr_signal.send(error);
        }
        result
    });
    let mut input = worker.stdin.take().unwrap();
    let (writer, exchange) = match requests {
        OwnedRequests::Batch(frames) => (
            Some(thread::spawn(move || input.write_all(frames.as_bytes()))),
            None,
        ),
        OwnedRequests::StepwisePlacement => (None, Some(input)),
    };
    let stdout = thread::spawn(move || {
        let result = collect_owned_replies(out, exchange);
        if let Err(error) = &result {
            let _ = failed.send(*error);
        }
        result
    });
    let limit = Instant::now() + timeout;
    let status = loop {
        if let Ok(error) = errors.try_recv() {
            break Err(error);
        }
        match worker.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < limit => thread::sleep(Duration::from_millis(5)),
            Ok(None) => break Err("owned worker deadline"),
            Err(_) => break Err("owned worker wait failed"),
        }
    };
    if status.is_err() {
        let _ = worker.kill();
        worker.wait().map_err(|_| "owned worker reap failed")?;
    }
    let input = writer
        .map(|thread| thread.join().map_err(|_| "owned worker input panicked"))
        .transpose()?;
    let stderr = stderr.join().map_err(|_| "owned worker stderr panicked")?;
    let stdout = stdout.join().map_err(|_| "owned worker stdout panicked")?;
    // Check early reason before interpreting I/O shortened by cancellation.
    let status = status?;
    stderr?;
    let stdout = stdout?;
    if !status.success() {
        return Err("owned worker bad exit status");
    }
    if let Some(input) = input {
        input.map_err(|_| "owned worker input failed")?;
    }
    Ok(stdout.replace("\r\n", "\n"))
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn dispatch_owned_transport_reaps_stalled_workers_on_invalid_output() {
    for (fixture, reason) in [
        (
            "--fixture-oversized-ready-then-hang",
            "owned worker invalid reply frame",
        ),
        ("--fixture-stderr-then-hang", "owned worker unexpected stderr"),
    ] {
        let started = Instant::now();
        assert_eq!(
            owned_worker_result("HELLO J0-1\n", Some(fixture), Duration::from_secs(30)),
            Err(reason),
        );
        assert!(started.elapsed() < Duration::from_secs(15));
    }
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn guarded_owned_block_place_commits_only_after_an_affirmative_decision() {
    use BlockPlaceDecision::{Cancelled, Proceed};
    use BlockPlaceDispatchError::{Listener, NotAdmitted};

    fn parse_block_reply(frame: &str) -> Result<BlockPlaceDecision, &str> {
        match frame {
            "OK BLOCKPLACE proceed" => Ok(Proceed),
            "OK BLOCKPLACE cancelled" => Ok(Cancelled),
            _ => Err(frame),
        }
    }

    let [actor, other] = [Actor(1), Actor(2)];
    let [own, remote, foreign] = [RegionId(1), RegionId(2), RegionId(3)];
    let interest = EventInterest::default();
    let mut coordinator = PluginCoordination::default();
    assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
    let ticket = coordinator.park(actor, own, &[(remote, false)]).unwrap();
    let must_not_call = || -> Result<BlockPlaceDecision, &str> { panic!("callback outside dispatch scope") };
    assert_eq!(
        coordinator.before_block_place(actor, ticket, own, &interest, must_not_call),
        Err(NotAdmitted)
    );
    assert!(coordinator.parked(ticket, remote));
    assert_eq!(
        coordinator.before_block_place(actor, ticket, own, &interest, must_not_call),
        Ok(Proceed)
    );
    interest.publish(&[EventKind::BlockPlace]);
    assert_eq!(
        coordinator.before_block_place(other, ticket, remote, &interest, must_not_call),
        Err(NotAdmitted)
    );
    assert_eq!(
        coordinator.before_block_place(actor, ticket, foreign, &interest, must_not_call),
        Err(NotAdmitted)
    );

    let mut synthetic_block = "air";
    for (command, expected) in [
        ("BLOCKPLACE cancel", Ok(Cancelled)),
        ("BLOCKPLACE typo", Err(Listener("ERR OPCODE"))),
        ("BLOCKPLACE allow", Ok(Proceed)),
    ] {
        let transcript = coordinator.before_block_place(actor, ticket, remote, &interest, || {
            let text = run_owned_worker(&format!(
                "HELLO J0-1\nLOAD\nENABLE\nEVENT join\n{command}\nDISABLE\nSTOP\n"
            ));
            let lines: Vec<_> = text.lines().collect();
            assert_eq!(lines.len(), 7);
            assert_eq!(
                &lines[..4],
                &["OK READY", "OK LOAD", "OK ENABLE", "OK EVENT join"]
            );
            assert_eq!(&lines[5..], &["OK DISABLE", "OK STOP"]);
            parse_block_reply(lines[4]).map_err(str::to_owned)
        });
        assert_eq!(
            transcript,
            expected.map_err(|e| match e {
                Listener(s) => Listener(s.to_owned()),
                NotAdmitted => NotAdmitted,
            })
        );
        if transcript == Ok(Proceed) {
            synthetic_block = "stone";
        }
        assert_eq!(
            synthetic_block,
            if command == "BLOCKPLACE allow" {
                "stone"
            } else {
                "air"
            }
        );
    }
    assert_eq!(coordinator.release(actor, ticket), Some(vec![remote]));
    assert_eq!(
        coordinator.before_block_place(actor, ticket, remote, &interest, must_not_call),
        Err(NotAdmitted)
    );
    assert!(coordinator.resumed(ticket, remote));
    assert!(coordinator.finish_release(actor, ticket));
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn approved_jdk_reply_cannot_commit_a_stale_chunk_snapshot() {
    use morecore_data::BlockState;
    use morecore_server::{
        plugin_block_place::{PlacementError, PlacementOwner, PreparedBlockPlace},
        plugin_block_view::ViewStamp,
    };
    use morecore_types::{BlockPos, Dimension};
    use morecore_world::Chunk;

    let actor = Actor(78);
    let region = RegionId(4);
    let mut coordinator = PluginCoordination::default();
    assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
    let ticket = coordinator.park(actor, region, &[]).unwrap();
    let owner = PlacementOwner {
        actor,
        ticket,
        region,
    };
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);

    let pos = BlockPos::new(-1, 10, -1);
    let mut stamp = ViewStamp {
        dimension: Dimension::Nether,
        chunk: pos.chunk(),
        incarnation: 1,
        revision: 12,
    };
    let mut chunk = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    let stone = BlockState::default_of("stone").unwrap();
    let approve = |chunk: &Chunk, stamp| {
        PreparedBlockPlace::prepare(&coordinator, owner, chunk, stamp, pos, stone)
            .unwrap()
            .dispatch(&coordinator, &interest, || {
                let wire = run_owned_worker("HELLO J0-1\nLOAD\nENABLE\nEVENT join\nBLOCKPLACE allow\nDISABLE\nSTOP\n");
                if wire == "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nOK BLOCKPLACE proceed\nOK DISABLE\nOK STOP\n" {
                    Ok(BlockPlaceDecision::Proceed)
                } else {
                    Err(wire)
                }
            })
            .unwrap()
            .unwrap()
    };

    let approved_before_edit = approve(&chunk, stamp);
    // Simulate the owner changing a different block before applying the reply.
    chunk.set_block(14, 10, 15, stone).unwrap();
    stamp.revision += 1;
    assert_eq!(
        approved_before_edit.compare_and_commit(&coordinator, owner, &mut stamp, &mut chunk),
        Err(PlacementError::StaleSnapshot)
    );
    assert_eq!(chunk.block(15, 10, 15), BlockState::AIR);
    assert_eq!(chunk.block(14, 10, 15), stone);
    assert_eq!(stamp.revision, 13);

    // A replacement holder can have the same location, revision and target
    // block. Only its host-assigned loaded identity distinguishes it.
    let approved_before_replacement = approve(&chunk, stamp);
    let mut replacement = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    stamp.incarnation = 2;
    assert_eq!(
        approved_before_replacement.compare_and_commit(&coordinator, owner, &mut stamp, &mut replacement),
        Err(PlacementError::StaleSnapshot)
    );
    assert_eq!(replacement.block(15, 10, 15), BlockState::AIR);
    assert_eq!(stamp.revision, 13);
    chunk = replacement;
    approve(&chunk, stamp)
        .compare_and_commit(&coordinator, owner, &mut stamp, &mut chunk)
        .unwrap();
    assert_eq!(chunk.block(15, 10, 15), stone);
    assert_eq!(stamp.revision, 14);
    assert_eq!(stamp.incarnation, 2);
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn owned_jdk_callback_runs_inside_one_scoped_host_budget() {
    let mut coordinator = PluginCoordination::default();
    let actor = Actor(77);
    let region = RegionId(14);
    assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
    let ticket = coordinator.park(actor, region, &[]).unwrap();
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);
    for command in ["allow", "cancel"] {
        let decision = coordinator.before_scoped_block_place(actor, ticket, region, &interest, |lease| {
            assert!(lease.consume());
            let wire = run_owned_worker(&format!(
                "HELLO J0-1\nLOAD\nENABLE\nEVENT join\nBLOCKPLACE {command}\nDISABLE\nSTOP\n"
            ));
            assert!(lease.consume());
            assert!(!lease.consume());
            let answer = if command == "allow" { "proceed" } else { "cancelled" };
            if wire != format!("OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nOK BLOCKPLACE {answer}\nOK DISABLE\nOK STOP\n") {
                return Err(wire);
            }
            Ok(if command == "allow" { BlockPlaceDecision::Proceed } else { BlockPlaceDecision::Cancelled })
        });
        assert_eq!(
            decision,
            Ok(if command == "allow" {
                BlockPlaceDecision::Proceed
            } else {
                BlockPlaceDecision::Cancelled
            })
        );
    }
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn owned_jdk_listener_has_only_budgeted_block_data_from_its_admitted_snapshot() {
    use morecore_data::BlockState;
    use morecore_server::{
        plugin_block_view::{BlockViewValue, RegionBlockLease, ScopedBlockReadError, ViewStamp},
        plugin_coordination::ScopedBlockPlaceError,
    };
    use morecore_types::{BlockPos, Dimension};
    use morecore_world::Chunk;

    let mut coordinator = PluginCoordination::default();
    let actor = Actor(72);
    let [own, peer, unrelated] = [RegionId(3), RegionId(4), RegionId(5)];
    assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
    let ticket = coordinator.park(actor, own, &[(peer, false)]).unwrap();
    let pos = BlockPos::new(-17, 10, -16);
    let stamp = ViewStamp {
        dimension: Dimension::Nether,
        chunk: pos.chunk(),
        incarnation: 1,
        revision: 9,
    };
    let mut chunk = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    chunk
        .set_block(15, 10, 0, BlockState::parse("oak_log[axis=x]").unwrap())
        .unwrap();
    let snapshot = RegionBlockLease::from_snapshot(peer, &chunk, stamp).unwrap();
    let other = RegionBlockLease::from_snapshot(unrelated, &chunk, stamp).unwrap();
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);
    assert_eq!(
        coordinator.before_block_place_with_reader(
            actor,
            ticket,
            &snapshot,
            &interest,
            |_| -> Result<BlockPlaceDecision, ()> { panic!("snapshot not admitted") }
        ),
        Err(ScopedBlockPlaceError::NotAdmitted)
    );
    assert!(coordinator.parked(ticket, peer));
    assert_eq!(
        coordinator.before_block_place_with_reader(
            actor,
            ticket,
            &other,
            &interest,
            |_| -> Result<BlockPlaceDecision, ()> { panic!("wrong region") }
        ),
        Err(ScopedBlockPlaceError::NotAdmitted)
    );

    for _ in 0..2 {
        assert_eq!(
            coordinator.before_block_place_with_reader(actor, ticket, &snapshot, &interest, |reader| {
                assert!(
                    reader
                        .read(
                            ViewStamp {
                                revision: 10,
                                ..stamp
                            },
                            pos
                        )
                        .is_none()
                );
                assert!(
                    reader
                        .read(
                            ViewStamp {
                                dimension: Dimension::End,
                                ..stamp
                            },
                            pos
                        )
                        .is_none()
                );
                assert!(reader.read(stamp, BlockPos::new(-16, 10, -16)).is_none());
                assert!(reader.read(stamp, BlockPos::new(-17, 256, -16)).is_none());
                let encode_fixture = |result: Result<BlockViewValue, ScopedBlockReadError>| match result {
                    Ok(value) => value.block_data,
                    Err(ScopedBlockReadError::Unavailable) => "unavailable".to_owned(),
                    Err(ScopedBlockReadError::BudgetExhausted) => "exhausted".to_owned(),
                };
                let values = [
                    encode_fixture(reader.read_result(stamp, BlockPos::new(-16, 10, -16))),
                    encode_fixture(reader.read_result(stamp, pos)),
                    encode_fixture(reader.read_result(stamp, BlockPos::new(-17, 11, -16))),
                    encode_fixture(reader.read_result(stamp, pos)),
                ];
                assert_eq!(
                    values,
                    [
                        "unavailable",
                        "minecraft:oak_log[axis=x]",
                        "minecraft:air",
                        "exhausted"
                    ]
                );
                let mut frames = String::from("HELLO J0-1\nLOAD\nENABLE\nEVENT join\n");
                for value in &values {
                    frames.push_str(&format!("BLOCKDATA {value}\n"));
                }
                frames.push_str("BLOCKPLACE cancel\nDISABLE\nSTOP\n");
                let transcript = run_owned_worker(&frames);
                assert_eq!(
                    transcript,
                    concat!(
                        "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\n",
                        "OK CONSUMED unavailable\nOK CONSUMED minecraft:oak_log[axis=x]\n",
                        "OK CONSUMED minecraft:air\nOK CONSUMED exhausted\n",
                        "OK BLOCKPLACE cancelled\nOK DISABLE\nOK STOP\n"
                    )
                );
                Ok::<_, ()>(BlockPlaceDecision::Cancelled)
            }),
            Ok(BlockPlaceDecision::Cancelled)
        );
    }
    assert_eq!(coordinator.release(actor, ticket), Some(vec![peer]));
    assert_eq!(
        coordinator.before_block_place_with_reader(
            actor,
            ticket,
            &snapshot,
            &interest,
            |_| -> Result<BlockPlaceDecision, ()> { panic!("released") }
        ),
        Err(ScopedBlockPlaceError::NotAdmitted)
    );
    assert_eq!(
        chunk.block(15, 10, 0),
        BlockState::parse("oak_log[axis=x]").unwrap()
    );
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OwnedReplyError {
    Framing,
    WrongRequest,
    InvalidReply,
}

/// Only for the fixed test worker's one-decision lifetime. This is
/// correlation against a trusted subprocess, not transport authentication.
fn correlated_owned_reply(wire: &str, request: u32) -> Result<BlockPlaceDecision, OwnedReplyError> {
    let mut lines = wire.split_terminator('\n');
    for expected in ["OK READY", "OK LOAD", "OK ENABLE", "OK EVENT join"] {
        if lines.next() != Some(expected) {
            return Err(OwnedReplyError::Framing);
        }
    }
    let frame = lines.next().ok_or(OwnedReplyError::Framing)?;
    if lines.next() != Some("OK DISABLE")
        || lines.next() != Some("OK STOP")
        || lines.next().is_some()
        || !wire.ends_with('\n')
    {
        return Err(OwnedReplyError::Framing);
    }
    let mut parts = frame
        .strip_prefix("OK BLOCKPLACE ")
        .ok_or(OwnedReplyError::InvalidReply)?
        .split(' ');
    let tag = parts.next().ok_or(OwnedReplyError::InvalidReply)?;
    if tag != request.to_string() {
        return Err(OwnedReplyError::WrongRequest);
    }
    let decision = match parts.next() {
        Some("proceed") => BlockPlaceDecision::Proceed,
        Some("cancelled") => BlockPlaceDecision::Cancelled,
        _ => return Err(OwnedReplyError::InvalidReply),
    };
    if parts.next().is_some() {
        return Err(OwnedReplyError::InvalidReply);
    }
    Ok(decision)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OwnedCallbackError {
    Transport(&'static str),
    Protocol(OwnedReplyError),
}

fn owned_placement_decision(
    fixture: Option<&str>,
    timeout: Duration,
) -> Result<BlockPlaceDecision, OwnedCallbackError> {
    let output = run_worker_transport(OwnedRequests::StepwisePlacement, fixture, timeout)
        .map_err(OwnedCallbackError::Transport)?;
    correlated_owned_reply(&output, 43).map_err(OwnedCallbackError::Protocol)
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn owned_jdk_correlated_decision_refuses_replay_duplicate_and_misframing_before_write() {
    use morecore_data::BlockState;
    use morecore_server::{
        plugin_block_place::{PlacementOwner, PreparedBlockPlace},
        plugin_block_view::ViewStamp,
    };
    use morecore_types::{BlockPos, Dimension};
    use morecore_world::Chunk;

    let worker = |command| {
        run_owned_worker(&format!(
            "HELLO J0-1\nLOAD\nENABLE\nEVENT join\n{command}\nDISABLE\nSTOP\n"
        ))
    };
    let oldest = worker("BLOCKPLACE 41 allow");
    assert_eq!(
        correlated_owned_reply(&oldest, 41),
        Ok(BlockPlaceDecision::Proceed)
    );
    let rejected = worker("BLOCKPLACE 42 cancel");
    let current = worker("BLOCKPLACE 43 allow");
    let duplicate = current.replace("OK DISABLE\n", "OK BLOCKPLACE 43 proceed\nOK DISABLE\n");
    let malformed = current.replace("43 proceed", "43 proceed extra");
    let out_of_order = current.replace(
        "OK BLOCKPLACE 43 proceed\nOK DISABLE\n",
        "OK DISABLE\nOK BLOCKPLACE 43 proceed\n",
    );
    let truncated = current.trim_end_matches('\n');

    let mut coordinator = PluginCoordination::default();
    let actor = Actor(66);
    let region = RegionId(8);
    assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
    let ticket = coordinator.park(actor, region, &[]).unwrap();
    let owner = PlacementOwner {
        actor,
        ticket,
        region,
    };
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);
    let pos = BlockPos::new(-1, 10, -1);
    let mut stamp = ViewStamp {
        dimension: Dimension::Nether,
        chunk: pos.chunk(),
        incarnation: 1,
        revision: 6,
    };
    let mut chunk = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    let stone = BlockState::default_of("stone").unwrap();
    use OwnedReplyError::{Framing, InvalidReply, WrongRequest};
    for (wire, request, expected) in [
        (oldest.as_str(), 43, Err(WrongRequest)),
        (duplicate.as_str(), 43, Err(Framing)),
        (malformed.as_str(), 43, Err(InvalidReply)),
        (out_of_order.as_str(), 43, Err(Framing)),
        (truncated, 43, Err(Framing)),
        (rejected.as_str(), 42, Ok(BlockPlaceDecision::Cancelled)),
        (current.as_str(), 43, Ok(BlockPlaceDecision::Proceed)),
    ] {
        let approval = PreparedBlockPlace::prepare(&coordinator, owner, &chunk, stamp, pos, stone)
            .unwrap()
            .dispatch(&coordinator, &interest, || {
                let reply = correlated_owned_reply(wire, request);
                assert_eq!(reply, expected);
                reply
            });
        match expected {
            Ok(BlockPlaceDecision::Proceed) => {
                approval
                    .unwrap()
                    .unwrap()
                    .compare_and_commit(&coordinator, owner, &mut stamp, &mut chunk)
                    .unwrap();
                assert_eq!(chunk.block(15, 10, 15), stone);
                assert_eq!(stamp.revision, 7);
            }
            Ok(BlockPlaceDecision::Cancelled) => assert!(approval.unwrap().is_none()),
            Err(expected) => assert!(
                matches!(approval, Err(BlockPlaceDispatchError::Listener(actual)) if expected == actual)
            ),
        }
        if expected != Ok(BlockPlaceDecision::Proceed) {
            assert_eq!(chunk.block(15, 10, 15), BlockState::AIR);
            assert_eq!(stamp.revision, 6);
        }
    }
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn prepared_place_rejects_stale_snapshot_before_granting_its_scoped_reader() {
    use morecore_data::BlockState;
    use morecore_server::{
        plugin_block_place::{PlacementError, PlacementOwner, PreparedBlockPlace, PreparedDispatchError},
        plugin_block_view::ViewStamp,
    };
    use morecore_types::{BlockPos, Dimension};
    use morecore_world::Chunk;

    let mut coordinator = PluginCoordination::default();
    let actor = Actor(67);
    let region = RegionId(8);
    assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
    let ticket = coordinator.park(actor, region, &[]).unwrap();
    let owner = PlacementOwner {
        actor,
        ticket,
        region,
    };
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);
    let pos = BlockPos::new(-1, 10, -1);
    let mut stamp = ViewStamp {
        dimension: Dimension::Nether,
        chunk: pos.chunk(),
        incarnation: 1,
        revision: 6,
    };
    let mut chunk = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    let log = BlockState::parse("oak_log[axis=x]").unwrap();
    let stone = BlockState::default_of("stone").unwrap();
    let prepare = |coordinator: &PluginCoordination, chunk: &Chunk, stamp| {
        PreparedBlockPlace::prepare(coordinator, owner, chunk, stamp, pos, stone).unwrap()
    };
    let old = prepare(&coordinator, &chunk, stamp);
    let changed = prepare(&coordinator, &chunk, stamp);
    assert!(matches!(
        old.dispatch_scoped(
            &mut coordinator,
            &chunk,
            ViewStamp { revision: 7, ..stamp },
            &interest,
            |_| -> Result<BlockPlaceDecision, ()> { panic!("stale revision reached callback") }
        ),
        Err(PreparedDispatchError::Snapshot(PlacementError::StaleSnapshot))
    ));
    chunk.set_block(15, 10, 15, log).unwrap();
    assert!(matches!(
        changed.dispatch_scoped(
            &mut coordinator,
            &chunk,
            stamp,
            &interest,
            |_| -> Result<BlockPlaceDecision, ()> { panic!("changed block reached callback") }
        ),
        Err(PreparedDispatchError::Snapshot(PlacementError::ChangedBlock))
    ));
    stamp.revision = 7;
    let fresh = prepare(&coordinator, &chunk, stamp);
    let permit = fresh.dispatch_scoped(&mut coordinator, &chunk, stamp, &interest, |reader| {
        let data = reader.read(stamp, pos).unwrap().block_data;
        assert_eq!(data, "minecraft:oak_log[axis=x]");
        let value = run_owned_worker(&format!("HELLO J0-1\nLOAD\nENABLE\nEVENT join\nBLOCKDATA {data}\nBLOCKPLACE 43 allow\nDISABLE\nSTOP\n"));
        let expected = "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nOK CONSUMED minecraft:oak_log[axis=x]\nOK BLOCKPLACE 43 proceed\nOK DISABLE\nOK STOP\n";
        if value == expected { Ok(BlockPlaceDecision::Proceed) } else { Err(value) }
    }).unwrap().unwrap();
    assert_eq!(chunk.block(15, 10, 15), log);
    assert_eq!(stamp.revision, 7);
    permit
        .compare_and_commit(&coordinator, owner, &mut stamp, &mut chunk)
        .unwrap();
    assert_eq!(chunk.block(15, 10, 15), stone);
    assert_eq!(stamp.revision, 8);
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn owned_placement_callback_failure_releases_scope_before_fifo_successor() {
    use morecore_data::BlockState;
    use morecore_server::{
        plugin_block_place::{
            FailureRelease, PlacementError, PlacementOwner, PreparedBlockPlace, PreparedDispatchError,
            PreparedReleaseError,
        },
        plugin_block_view::ViewStamp,
        plugin_coordination::ScopedBlockPlaceError,
    };
    use morecore_types::{BlockPos, Dimension};
    use morecore_world::Chunk;

    let mut coordinator = PluginCoordination::default();
    let [first, next, later] = [Actor(80), Actor(81), Actor(82)];
    let [own, peer] = [RegionId(6), RegionId(7)];
    assert_eq!(coordinator.enter(first), Some(Admission::Acquired));
    assert_eq!(coordinator.enter(next), Some(Admission::Queued));
    let ticket = coordinator.park(first, own, &[(peer, false)]).unwrap();
    assert!(coordinator.parked(ticket, peer));
    let owner = PlacementOwner {
        actor: first,
        ticket,
        region: peer,
    };
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);
    let pos = BlockPos::new(-1, 10, -1);
    let mut stamp = ViewStamp {
        dimension: Dimension::Nether,
        chunk: pos.chunk(),
        incarnation: 1,
        revision: 3,
    };
    let mut chunk = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    let stone = BlockState::default_of("stone").unwrap();
    let prepare = |coordinator: &PluginCoordination, owner: PlacementOwner, chunk: &Chunk, stamp| {
        PreparedBlockPlace::prepare(coordinator, owner, chunk, stamp, pos, stone).unwrap()
    };
    let old = prepare(&coordinator, owner, &chunk, stamp);
    let stale = prepare(&coordinator, owner, &chunk, stamp).dispatch_scoped_or_release(
        &mut coordinator,
        &chunk,
        ViewStamp { revision: 4, ..stamp },
        &interest,
        |_| -> Result<BlockPlaceDecision, ()> { panic!("stale callback ran") },
    );
    assert!(matches!(
        stale,
        Err(PreparedReleaseError {
            cause: PreparedDispatchError::Snapshot(PlacementError::StaleSnapshot),
            release: FailureRelease::NotNeeded,
        })
    ));
    assert!(coordinator.may_read_region(first, ticket, peer));

    let failed = prepare(&coordinator, owner, &chunk, stamp).dispatch_scoped_or_release(
        &mut coordinator,
        &chunk,
        stamp,
        &interest,
        |reader| -> Result<BlockPlaceDecision, &str> {
            assert_eq!(reader.read(stamp, pos).unwrap().block_data, "minecraft:air");
            let output = run_owned_worker(
                "HELLO J0-1\nLOAD\nENABLE\nEVENT join\nBLOCKPLACE fail\nBLOCKPLACE allow\nTRACE\nSTOP\n",
            );
            assert_eq!(
                output,
                concat!(
                    "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nERR CALLBACK\n",
                    "ERR STATE\nOK TRACE 1 1 0 0 1\nOK STOP\n"
                )
            );
            Err("owned callback failed")
        },
    );
    assert!(matches!(
        failed,
        Err(PreparedReleaseError {
            cause: PreparedDispatchError::Dispatch(ScopedBlockPlaceError::Listener("owned callback failed")),
            release: FailureRelease::Started(ref peers),
        }) if peers == &[peer]
    ));
    assert_eq!(chunk.block(15, 10, 15), BlockState::AIR);
    assert_eq!(stamp.revision, 3);

    assert_eq!(coordinator.release(first, ticket), None);
    assert!(matches!(
        old.dispatch_scoped(
            &mut coordinator,
            &chunk,
            stamp,
            &interest,
            |_| -> Result<BlockPlaceDecision, ()> { panic!("released callback ran") }
        ),
        Err(PreparedDispatchError::Dispatch(
            ScopedBlockPlaceError::NotAdmitted
        ))
    ));
    assert_eq!(coordinator.enter(next), Some(Admission::Queued));
    assert_eq!(coordinator.enter(later), Some(Admission::Queued));
    assert!(!coordinator.finish_release(first, ticket));
    assert!(coordinator.resumed(ticket, peer));
    assert!(coordinator.finish_release(first, ticket));
    assert_eq!(coordinator.enter(later), Some(Admission::Queued));
    assert_eq!(coordinator.enter(next), Some(Admission::Acquired));

    let fresh = coordinator.park(next, peer, &[]).unwrap();
    assert_ne!(fresh, ticket);
    let successor = PlacementOwner {
        actor: next,
        ticket: fresh,
        region: peer,
    };
    let permit = prepare(&coordinator, successor, &chunk, stamp)
        .dispatch_scoped(&mut coordinator, &chunk, stamp, &interest, |reader| {
            assert!(reader.read(stamp, pos).is_some());
            assert!(reader.read(stamp, pos).is_some());
            assert!(reader.read(stamp, pos).is_none());
            owned_placement_decision(None, Duration::from_secs(8))
        })
        .unwrap()
        .unwrap();
    permit
        .compare_and_commit(&coordinator, successor, &mut stamp, &mut chunk)
        .unwrap();
    assert_eq!(chunk.block(15, 10, 15), stone);
    assert_eq!(stamp.revision, 4);
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn failed_owned_transport_closes_terminal_dispatch_without_a_permit() {
    use morecore_data::BlockState;
    use morecore_server::{
        plugin_block_place::{
            FailureRelease, PlacementOwner, PreparedBlockPlace, PreparedDispatchError, PreparedReleaseError,
            TerminalPlacement,
        },
        plugin_block_view::ViewStamp,
        plugin_coordination::ScopedBlockPlaceError,
    };
    use morecore_types::{BlockPos, Dimension};
    use morecore_world::Chunk;

    let mut coordinator = PluginCoordination::default();
    let [owner, successor] = [Actor(55), Actor(56)];
    let [own, peer] = [RegionId(7), RegionId(8)];
    assert_eq!(coordinator.enter(owner), Some(Admission::Acquired));
    assert_eq!(coordinator.enter(successor), Some(Admission::Queued));
    let ticket = coordinator.park(owner, own, &[(peer, false)]).unwrap();
    assert!(coordinator.parked(ticket, peer));
    let attempt = PlacementOwner {
        actor: owner,
        ticket,
        region: peer,
    };
    let pos = BlockPos::new(-1, 10, -1);
    let mut stamp = ViewStamp {
        dimension: Dimension::Nether,
        chunk: pos.chunk(),
        incarnation: 1,
        revision: 6,
    };
    let mut chunk = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    let stone = BlockState::default_of("stone").unwrap();
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);
    let first = PreparedBlockPlace::prepare(&coordinator, attempt, &chunk, stamp, pos, stone).unwrap();
    let outcome = first.dispatch_terminal_scoped(&mut coordinator, &chunk, stamp, &interest, |reader| {
        assert_eq!(reader.read(stamp, pos).unwrap().block_data, "minecraft:air");
        owned_placement_decision(
            Some("--fixture-oversized-ready-then-hang"),
            Duration::from_secs(30),
        )
    });
    assert!(matches!(outcome, Err(PreparedReleaseError {
        cause: PreparedDispatchError::Dispatch(ScopedBlockPlaceError::Listener(
            OwnedCallbackError::Transport("owned worker invalid reply frame"),
        )),
        release: FailureRelease::Started(ref peers),
    }) if peers.as_slice() == [peer]));
    assert_eq!(chunk.block(15, 10, 15), BlockState::AIR);
    assert_eq!(stamp.revision, 6);
    assert!(!coordinator.may_read_region(owner, ticket, peer));
    assert_eq!(coordinator.enter(successor), Some(Admission::Queued));
    assert!(!coordinator.finish_release(owner, ticket));
    assert!(coordinator.resumed(ticket, peer));
    assert!(coordinator.finish_release(owner, ticket));

    assert_eq!(coordinator.enter(successor), Some(Admission::Acquired));
    let fresh = coordinator.park(successor, peer, &[]).unwrap();
    let attempt = PlacementOwner {
        actor: successor,
        ticket: fresh,
        region: peer,
    };
    let approved = PreparedBlockPlace::prepare(&coordinator, attempt, &chunk, stamp, pos, stone).unwrap();
    let TerminalPlacement::Approved(permit) = approved
        .dispatch_terminal_scoped(&mut coordinator, &chunk, stamp, &interest, |_| {
            owned_placement_decision(None, Duration::from_secs(8))
        })
        .unwrap()
    else {
        panic!("fresh owned response did not grant a permit");
    };
    permit
        .compare_and_commit(&coordinator, attempt, &mut stamp, &mut chunk)
        .unwrap();
    assert_eq!(chunk.block(15, 10, 15), stone);
    assert_eq!(stamp.revision, 7);
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn owned_stepwise_transport_does_not_send_events_past_a_bad_enable_reply() {
    let fixture = Some("--fixture-invalid-enable-witness");
    let started = Instant::now();
    assert_eq!(
        owned_placement_decision(fixture, Duration::from_secs(30)),
        Err(OwnedCallbackError::Transport(
            "owned worker unexpected step reply"
        )),
    );
    assert!(started.elapsed() < Duration::from_secs(15));

    // The witness would report stderr immediately if the host had sent even
    // one additional request before validating the activation response.
    let pipelined = "HELLO J0-1\nLOAD\nENABLE\nEVENT join\nBLOCKPLACE 43 allow\nDISABLE\nSTOP\n";
    assert_eq!(
        owned_worker_result(pipelined, fixture, Duration::from_secs(30)),
        Err("owned worker unexpected stderr"),
    );
    assert_eq!(
        owned_placement_decision(None, Duration::from_secs(8)),
        Ok(BlockPlaceDecision::Proceed)
    );
}

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn loaded_owned_archive_callback_controls_a_real_scoped_placement_permit() {
    use morecore_data::BlockState;
    use morecore_server::{
        plugin_block_place::{PlacementOwner, PreparedBlockPlace, TerminalPlacement},
        plugin_block_view::ViewStamp,
    };
    use morecore_types::{BlockPos, Dimension};
    use morecore_world::Chunk;

    let mut coordinator = PluginCoordination::default();
    let actor = Actor(74);
    let region = RegionId(8);
    let interest = EventInterest::default();
    interest.publish(&[EventKind::BlockPlace]);
    let pos = BlockPos::new(-1, 10, -1);
    let mut stamp = ViewStamp {
        dimension: Dimension::Nether,
        chunk: pos.chunk(),
        incarnation: 1,
        revision: 6,
    };
    let mut chunk = Chunk::new_in_dimension(stamp.chunk, 0, 256, 0, stamp.dimension);
    let stone = BlockState::default_of("stone").unwrap();
    for (mode, must_commit) in [
        ("--fixture-owned-archive-cancel", false),
        ("--fixture-owned-archive-allow", true),
    ] {
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        let ticket = coordinator.park(actor, region, &[]).unwrap();
        let owner = PlacementOwner {
            actor,
            ticket,
            region,
        };
        let request = PreparedBlockPlace::prepare(&coordinator, owner, &chunk, stamp, pos, stone).unwrap();
        let outcome = request
            .dispatch_terminal_scoped(&mut coordinator, &chunk, stamp, &interest, |reader| {
                assert_eq!(reader.read(stamp, pos).unwrap().block_data, "minecraft:air");
                owned_placement_decision(Some(mode), Duration::from_secs(8))
            })
            .unwrap();
        assert_eq!(chunk.block(15, 10, 15), BlockState::AIR);
        assert_eq!(stamp.revision, 6);
        if must_commit {
            let TerminalPlacement::Approved(permit) = outcome else {
                panic!("owned archive did not approve");
            };
            let commit =
                permit.compare_and_commit_then_release(&mut coordinator, owner, &mut stamp, &mut chunk);
            assert_eq!(commit.commit, Ok(()));
            assert_eq!(chunk.block(15, 10, 15), stone);
            assert_eq!(stamp.revision, 7);
        } else {
            assert!(matches!(outcome, TerminalPlacement::Cancelled(ref peers) if peers.is_empty()));
        }
        assert!(coordinator.finish_release(actor, ticket));
    }
}
