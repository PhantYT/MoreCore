use std::{
    io::{Read, Write},
    process::{Command, Stdio},
};

const REQUESTS: [&str; 4] = [
    "1 vault-report guest",
    "2 vault-info owner",
    "3 vault-report owner",
    "4 vault-report retired",
];
const REPLIES: [&str; 4] = [
    "OWNED 1 DENIED vault-report",
    "OWNED 2 HANDLED vault-info",
    "OWNED 3 HANDLED vault-report",
    "OWNED 4 UNKNOWN vault-report",
];

fn owned_transcript(output: &str) -> Option<Vec<String>> {
    let mut records = output.lines().filter(|line| line.starts_with("OWNED "));
    for expected in REPLIES {
        if records.next() != Some(expected) {
            return None;
        }
    }
    records
        .next()
        .is_none()
        .then(|| REPLIES.map(str::to_owned).to_vec())
}

pub(crate) fn run_owned_dialogue(requests: [&str; 4]) -> Vec<String> {
    assert_eq!(requests, REQUESTS, "unexpected owned request transcript");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pins = ["MC_PAPER_JDK21", "MC_PAPER_API", "MC_PAPER_LIBS"]
        .map(|name| std::env::var_os(name).unwrap_or_else(|| panic!("missing {name}")));
    let mut command = Command::new("python3");
    command
        .arg(root.join("tools/plugin-preflight/test-paper-owned-bootstrap.py"))
        .args(pins);
    run_fixed_dialogue(command, requests)
}

/// Test-only API-shaped owned Java fixture, not the pinned genuine Paper test.
pub(crate) fn run_fixture_dialogue(requests: [&str; 4]) -> Vec<String> {
    assert_eq!(requests, REQUESTS, "unexpected owned request transcript");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let jdk = std::env::var_os("MC_OWNED_JDK21").expect("missing MC_OWNED_JDK21");
    let mut command = Command::new("python3");
    command
        .arg(root.join("tools/plugin-preflight/test-bukkit-commands-host.py"))
        .arg(jdk);
    run_fixed_dialogue(command, requests)
}

fn run_fixed_dialogue(mut command: Command, requests: [&str; 4]) -> Vec<String> {
    let mut child = command
        .arg("--command-dialogue")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for request in requests {
        writeln!(input, "{}", request).unwrap();
    }
    drop(input);
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .take(4097)
        .read_to_end(&mut output)
        .unwrap();
    if output.len() > 4096 {
        let _ = child.kill();
        let _ = child.wait();
        panic!("owned dialogue produced oversized output");
    }
    assert!(child.wait().unwrap().success());
    let output = std::str::from_utf8(&output).unwrap();
    owned_transcript(output).expect("unexpected owned reply transcript")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_reply_boundary_rejects_replayed_missing_reordered_and_noncanonical_records() {
        let good = REPLIES.join("\n");
        assert_eq!(
            owned_transcript(&format!("debug\n{good}\npass\n")).unwrap(),
            REPLIES
        );
        for bad in [
            format!("{good}\n{}", REPLIES[0]),
            REPLIES[..3].join("\n"),
            [REPLIES[0], REPLIES[2], REPLIES[1], REPLIES[3]].join("\n"),
            good.replace("2 HANDLED", "2  HANDLED"),
            good.replace("4 UNKNOWN", "4 HANDLED"),
        ] {
            assert!(owned_transcript(&bad).is_none());
        }
    }

    #[test]
    #[ignore = "requires JDK 21 and uses owned API-shaped fixture classes"]
    fn owned_fixture_dialogue_matches_exact_outcomes() {
        assert_eq!(run_fixture_dialogue(REQUESTS), REPLIES);
    }

    #[test]
    #[should_panic(expected = "unexpected owned request transcript")]
    fn owned_request_boundary_refuses_embedded_record_before_child_spawn() {
        run_owned_dialogue([
            "1 vault-report guest\n2 vault-info owner",
            REQUESTS[1],
            REQUESTS[2],
            REQUESTS[3],
        ]);
    }
}
