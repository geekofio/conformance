//! Runs the core list against the stand-in and compares what each test came to.

use std::time::Duration;

use geekofio_conformance::{
    BaseUrl, Config, Credentials, List, LogSink, Outcome, Registry, Report, run,
};

use super::{Fault, Gateway, LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN};

/// The tests the suite can drive.
pub const IDS: [&str; 35] = [
    "C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8", "C9", "C10", "C11", "C12", "C13", "C14", "C15",
    "C16", "C17", "C18", "C19", "C20", "C21", "C22", "C23", "C24", "C26", "C27", "C28", "C29",
    "C30", "C31", "C32", "C33", "C34", "C35", "C38",
];

/// Those of them that write. C21 only reads, so nothing that stands in the way of a write
/// touches it.
pub fn writing() -> Vec<&'static str> {
    IDS.into_iter().filter(|id| *id != "C21").collect()
}

pub async fn run_core(gateway: &Gateway, filter: &[&str], log: Option<LogSink>) -> Report {
    let config = config(gateway, filter, log);
    run(&Registry::standard().unwrap(), &config).await.unwrap()
}

/// The core list, with both roles' tokens.
pub fn config(gateway: &Gateway, filter: &[&str], log: Option<LogSink>) -> Config {
    let specs = [
        "lease-holder=LEASE".to_owned(),
        "role-holder=ROLE".to_owned(),
    ];
    let credentials = Credentials::from_specs(&specs, |variable| {
        let token = if variable == "LEASE" {
            LEASE_HOLDER_TOKEN
        } else {
            ROLE_HOLDER_TOKEN
        };
        Some(token.to_owned())
    })
    .unwrap();
    Config {
        agents: BaseUrl::parse(&gateway.url).unwrap(),
        people: BaseUrl::parse(&gateway.people_url).unwrap(),
        lists: vec![List::Core],
        filter: filter.iter().map(|id| (*id).to_owned()).collect(),
        timeout: Duration::from_secs(30),
        credentials,
        log,
    }
}

pub fn outcomes(report: &Report) -> Vec<(&str, Outcome)> {
    report.tests.iter().map(|t| (t.id, t.outcome)).collect()
}

/// Every drivable test passes but those named, which all end as `outcome`. Those conformance.md
/// marks `[stub]` are not run.
pub fn assert_only(report: &Report, named: &[&str], outcome: Outcome) {
    let all: Vec<String> = (1..=40).map(|n| format!("C{n}")).collect();
    let expected: Vec<(&str, Outcome)> = all
        .iter()
        .map(|id| {
            let id = id.as_str();
            let ended = if named.contains(&id) {
                outcome
            } else if IDS.contains(&id) {
                Outcome::Passed
            } else {
                Outcome::NotRun
            };
            (id, ended)
        })
        .collect();
    assert_eq!(outcomes(report), expected, "{report:#?}");
}

/// The named tests fail and no other, with exit status 1. `reason` pins which check caught the
/// first of them.
pub async fn caught(fault: Fault, ids: &[&str], reason: &str) {
    let gateway = Gateway::start(&[fault]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, ids, Outcome::Failed);
    assert_eq!(report.exit_code(), 1);
    let failed = report.tests.iter().find(|t| t.id == ids[0]).unwrap();
    let given = failed.reason.as_deref().unwrap();
    assert!(given.contains(reason), "{fault:?}: {given}");
    assert_eq!(gateway.lease_state(), "current");
}

/// `caught`, running only `among`, which holds every test that reaches what the fault changes.
pub async fn caught_among(fault: Fault, among: &[&str], ids: &[&str], reason: &str) {
    let gateway = Gateway::start(&[fault]);
    let report = run_core(&gateway, among, None).await;
    assert_eq!(report.tests.len(), among.len(), "{report:#?}");
    for (id, outcome) in outcomes(&report) {
        let expected = if ids.contains(&id) {
            Outcome::Failed
        } else {
            Outcome::Passed
        };
        assert_eq!(outcome, expected, "{fault:?} {id}: {report:#?}");
    }
    assert!(ids.iter().all(|id| among.contains(id)));
    assert_eq!(report.exit_code(), 1);
    let failed = report.tests.iter().find(|t| t.id == ids[0]).unwrap();
    let given = failed.reason.as_deref().unwrap();
    assert!(given.contains(reason), "{fault:?}: {given}");
    assert_eq!(gateway.lease_state(), "current");
}

/// One fault to a test, each run among the tests named first.
#[allow(unused_macros)]
macro_rules! faults_among {
    ($among:ident: $($name:ident: $fault:expr => $($id:literal)+, $reason:literal;)*) => {$(
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            gateway::harness::caught_among($fault, &$among, &[$($id),+], $reason).await;
        }
    )*};
}

/// The named tests are errored and no other.
pub async fn unjudged(fault: Fault, ids: &[&str]) {
    let gateway = Gateway::start(&[fault]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, ids, Outcome::Errored);
    assert_eq!(report.exit_code(), 2, "{fault:?}");
    assert_eq!(gateway.lease_state(), "current");
}

/// One fault to a test, each with the tests it fails.
#[allow(unused_macros)]
macro_rules! faults {
    ($($name:ident: $fault:expr => $($id:literal)+, $reason:literal;)*) => {$(
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            caught($fault, &[$($id),+], $reason).await;
        }
    )*};
}
