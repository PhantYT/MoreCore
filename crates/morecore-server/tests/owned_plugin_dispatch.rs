//! Only the repository-owned fixed J0LifecycleWorker is compiled for this test.
//! It is an offline Java subprocess, not a loaded Bukkit plugin or a live server.
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use morecore_server::{
    plugin_coordination::{BlockPlaceDecision, BlockPlaceDispatchError, PluginCoordination},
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
    let mut append = |coordinator: &PluginCoordination, actor, event, frame: &str| {
        if interest.if_interested(event, || coordinator.may_call(actor, ticket)) == Some(true) {
            frames.push_str(frame);
        }
    };
    append(&coordinator, actor, EventKind::Join, "EVENT join\n");
    interest.publish(&[EventKind::Join, EventKind::Chat]);
    append(&coordinator, actor, EventKind::Join, "EVENT join\n");
    assert!(coordinator.parked(ticket, remote));
    append(&coordinator, other, EventKind::Join, "EVENT join\n");
    append(&coordinator, actor, EventKind::Join, "EVENT join\n");
    append(&coordinator, actor, EventKind::Chat, "EVENT chat\n");
    assert_eq!(coordinator.release(actor, ticket), Some(vec![remote]));
    append(&coordinator, actor, EventKind::Chat, "EVENT chat\n");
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

fn run_owned_worker(frames: &str) -> String {
    let java = std::env::var_os("MC_OWNED_DISPATCH_JAVA").unwrap();
    let classes = std::env::var_os("MC_OWNED_DISPATCH_CLASSES").unwrap();
    let frames = frames.to_owned();
    let mut worker = Command::new(java)
        .env_clear()
        .current_dir(&classes)
        .arg("-cp")
        .arg(&classes)
        .arg("J0LifecycleWorker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = worker.stdout.take().unwrap();
    let stderr = worker.stderr.take().unwrap();
    let reader = |stream: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.take(4097).read_to_end(&mut bytes).unwrap();
            bytes
        })
    };
    let stdout = reader(Box::new(stdout));
    let stderr = reader(Box::new(stderr));
    let mut input = worker.stdin.take().unwrap();
    let writer = thread::spawn(move || input.write_all(frames.as_bytes()));
    let limit = Instant::now() + Duration::from_secs(8);
    let status = loop {
        if let Some(status) = worker.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= limit {
            let _ = worker.kill();
            let _ = worker.wait();
            panic!("owned worker did not stop in time");
        }
        thread::sleep(Duration::from_millis(5));
    };
    writer.join().unwrap().unwrap();
    assert!(status.success());
    assert!(stderr.join().unwrap().is_empty());
    String::from_utf8(stdout.join().unwrap())
        .unwrap()
        .replace("\r\n", "\n")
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
