//! Only the repository-owned fixed J0LifecycleWorker is compiled for this test.
//! It is an offline Java subprocess, not a loaded Bukkit plugin or a live server.
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use morecore_server::{
    plugin_coordination::PluginCoordination,
    plugin_event_interest::{EventInterest, EventKind},
    plugin_gate::{Actor, Admission},
    plugin_parking::RegionId,
};

#[test]
#[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
fn guarded_owned_java_dispatch_observes_only_permitted_events() {
    let java = std::env::var_os("MC_OWNED_DISPATCH_JAVA").unwrap();
    let classes = std::env::var_os("MC_OWNED_DISPATCH_CLASSES").unwrap();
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
    assert_eq!(
        String::from_utf8(stdout.join().unwrap())
            .unwrap()
            .replace("\r\n", "\n"),
        "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nOK EVENT chat\nOK DISABLE\nOK EVENTS 1 1 0\nOK TRACE 1 1 0 0 1\nOK STOP\n"
    );
}
