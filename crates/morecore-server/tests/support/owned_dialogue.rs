use std::{
    io::{Read, Write},
    process::{Command, Stdio},
};

pub(crate) fn run_owned_dialogue(requests: [&str; 4]) -> Vec<String> {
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
    output
        .lines()
        .filter(|line| line.starts_with("OWNED "))
        .map(str::to_owned)
        .collect()
}
