//! Test-only Rust transport contract for the existing first-party Paper bootstrap fixture.
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
};

#[derive(Clone, Copy)]
enum Request {
    GuestReport,
    OwnerInfo,
    OwnerReport,
    RetiredReport,
}

impl Request {
    fn frames(self) -> (&'static str, &'static str) {
        match self {
            Self::GuestReport => ("1 vault-report guest", "OWNED 1 DENIED vault-report"),
            Self::OwnerInfo => ("2 vault-info owner", "OWNED 2 HANDLED vault-info"),
            Self::OwnerReport => ("3 vault-report owner", "OWNED 3 HANDLED vault-report"),
            Self::RetiredReport => ("4 vault-report retired", "OWNED 4 UNKNOWN vault-report"),
        }
    }
}

#[test]
#[ignore = "requires pinned Paper API, dependency libraries, and JDK 21"]
fn owned_paper_command_dialogue_carries_exact_typed_outcomes() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pins = ["MC_PAPER_JDK21", "MC_PAPER_API", "MC_PAPER_LIBS"]
        .map(|name| std::env::var_os(name).unwrap_or_else(|| panic!("missing {name}")));
    let mut child = Command::new("python3")
        .arg(root.join("tools/plugin-preflight/test-paper-owned-bootstrap.py"))
        .args(pins)
        .arg("--command-dialogue")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let requests = [
        Request::GuestReport,
        Request::OwnerInfo,
        Request::OwnerReport,
        Request::RetiredReport,
    ];
    let mut input = child.stdin.take().unwrap();
    for request in requests {
        writeln!(input, "{}", request.frames().0).unwrap();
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
    let actual: Vec<_> = output.lines().filter(|line| line.starts_with("OWNED ")).collect();
    assert_eq!(actual, requests.map(|request| request.frames().1));
}
