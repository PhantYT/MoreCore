//! Test-only Rust transport contract for the existing first-party Paper bootstrap fixture.
#[path = "support/owned_dialogue.rs"]
mod owned_dialogue;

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
    let requests = [
        Request::GuestReport,
        Request::OwnerInfo,
        Request::OwnerReport,
        Request::RetiredReport,
    ];
    let actual = owned_dialogue::run_owned_dialogue(requests.map(|request| request.frames().0));
    assert_eq!(actual, requests.map(|request| request.frames().1));
}
