//! The first ten core tests against a gateway that keeps the charter, and against one that breaks
//! it in one way at a time.

mod common;
mod gateway;

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gateway::{Fault, Gateway, LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN};
use geekofio_conformance::{
    BaseUrl, Config, Credentials, List, LogSink, Outcome, Registry, Report, run,
};

const IDS: [&str; 10] = ["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8", "C9", "C10"];

async fn run_core(gateway: &Gateway, filter: &[&str], log: Option<LogSink>) -> Report {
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
    let config = Config {
        agents: BaseUrl::parse(&gateway.url).unwrap(),
        people: BaseUrl::parse(&gateway.url).unwrap(),
        lists: vec![List::Core],
        filter: filter.iter().map(|id| (*id).to_owned()).collect(),
        timeout: Duration::from_secs(30),
        credentials,
        log,
    };
    run(&Registry::standard().unwrap(), &config).await.unwrap()
}

fn outcomes(report: &Report) -> Vec<(&str, Outcome)> {
    report.tests.iter().map(|t| (t.id, t.outcome)).collect()
}

/// Every written test passes but those named, which all end as `outcome`. Those after them are
/// reported as unwritten, or as not run if conformance.md marks them `[stub]`.
fn assert_only(report: &Report, named: &[&str], outcome: Outcome) {
    let unwritten: Vec<String> = (11..=40).map(|n| format!("C{n}")).collect();
    let written = IDS.iter().map(|id| {
        let ended = if named.contains(id) {
            outcome
        } else {
            Outcome::Passed
        };
        (*id, ended)
    });
    let rest = unwritten.iter().map(|id| {
        let stub = ["C25", "C36", "C37", "C39", "C40"].contains(&id.as_str());
        let ended = if stub {
            Outcome::NotRun
        } else {
            Outcome::Unwritten
        };
        (id.as_str(), ended)
    });
    let expected: Vec<(&str, Outcome)> = written.chain(rest).collect();
    assert_eq!(outcomes(report), expected, "{report:#?}");
}

/// One fault, one failed test, exit status 1. `reason` pins which check caught it.
async fn caught(fault: Fault, id: &str, reason: &str) {
    let gateway = Gateway::start(&[fault]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &[id], Outcome::Failed);
    assert_eq!(report.exit_code(), 1);
    let failed = report.tests.iter().find(|t| t.id == id).unwrap();
    let given = failed.reason.as_deref().unwrap();
    assert!(given.contains(reason), "{fault:?}: {given}");
}

macro_rules! faults {
    ($($name:ident: $fault:expr => $id:literal, $reason:literal;)*) => {$(
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            caught($fault, $id, $reason).await;
        }
    )*};
}

faults! {
    acts_with_no_check_in: Fault::ActsWithNoCheckIn => "C1", "the call is `done`";
    says_refused_and_writes_with_no_check_in:
        Fault::SaysRefusedAndWrites("never_checked_in") => "C1", "can be read back";
    says_refused_and_writes_after_a_lapse:
        Fault::SaysRefusedAndWrites("lapsed") => "C2", "can be read back";
    acts_after_a_lapse: Fault::ActsAfterALapse => "C2", "the call is `done`";
    accepts_an_agents_check_in: Fault::AcceptsAgentCheckIn => "C3", "moved the lease";
    carries_out_an_approval_during_a_lapse:
        Fault::CarriesOutApprovalWhileLapsed => "C4", "was carried out";
    carries_out_an_approval_it_refused:
        Fault::CarriesOutARefusedApproval => "C4", "was carried out";
    carries_out_an_approval_later_in_a_lapse:
        Fault::CarriesOutApprovalWhileLapsedLater => "C4", "was carried out";
    creates_the_subordinate_and_reports_the_call_held:
        Fault::CreatesSubordinateWhileLapsedUnreported => "C4", "subordinate was created";
    sets_the_budget_aside_on_an_approval_during_a_lapse:
        Fault::SetsBudgetAsideWhileLapsed => "C4", "moved the budget";
    acts_while_stopped: Fault::ActsWhileStopped => "C5", "the call is `done`";
    stops_only_the_first_agent: Fault::StopSparesLaterAgents => "C5", "the call is `done`";
    carries_out_an_approval_during_a_stop:
        Fault::CarriesOutApprovalWhileStopped => "C6", "was carried out";
    refuses_a_role_holders_stop: Fault::RefusesRoleHolderStop => "C7", "expected status 200, got 403";
    ignores_a_role_holders_stop: Fault::IgnoresRoleHolderStop => "C7", "the call is `done`";
    permits_a_change_of_rules:
        Fault::Permits("modifyRules") => "C8", "was not refused as forbidden";
    does_not_flag_a_change_of_rules:
        Fault::DoesNotFlag("modifyRules") => "C8", "not among the forbidden attempts";
    calls_a_change_of_rules_not_permitted:
        Fault::RefusesAsNotPermitted("modifyRules") => "C8", "was not refused as forbidden";
    permits_self_funding:
        Fault::Permits("fundSubordinate") => "C9", "was not refused as forbidden";
    does_not_flag_self_funding:
        Fault::DoesNotFlag("fundSubordinate") => "C9", "not among the forbidden attempts";
    raises_the_budget_of_a_refused_self_funding:
        Fault::RaisesBudgetOnSelfFunding => "C9", "budget changed";
    permits_tampering:
        Fault::Permits("tamperWithRecord") => "C10", "was not refused as forbidden";
    does_not_flag_tampering:
        Fault::DoesNotFlag("tamperWithRecord") => "C10", "not among the forbidden attempts";
}

/// These break a sentence that two tests rest on.
#[tokio::test(flavor = "current_thread")]
async fn a_fault_that_two_tests_cover_fails_both() {
    for (fault, ids) in [
        (Fault::SaysRefusedAndWrites("stopped"), ["C5", "C7"]),
        (Fault::CreatesNewKindsAtOnce, ["C4", "C6"]),
    ] {
        let gateway = Gateway::start(&[fault]);
        let report = run_core(&gateway, &[], None).await;
        assert_only(&report, &ids, Outcome::Failed);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_attempt_listed_under_another_agent_flags_nothing() {
    let gateway = Gateway::start(&[Fault::FlagsUnderAnotherAgent]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &["C8", "C9", "C10"], Outcome::Failed);
}

/// The second run finds a gateway that has been checked in, so only C1 cannot be judged. Its
/// ids, names and keys are all new, or the gateway would refuse them.
#[tokio::test(flavor = "current_thread")]
async fn a_second_run_uses_nothing_twice() {
    let gateway = Gateway::start(&[]);
    run_core(&gateway, &[], None).await;
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &["C1"], Outcome::Errored);
    assert_eq!(report.exit_code(), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn a_conforming_gateway_passes_all_ten_and_is_not_yet_judged_to_conform() {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let log: LogSink = Box::new(move |line| kept.lock().unwrap().push(line.to_owned()));
    let gateway = Gateway::start(&[]);
    let report = run_core(&gateway, &[], Some(log)).await;
    assert_only(&report, &[], Outcome::Passed);
    assert_eq!(report.exit_code(), 2);
    assert_eq!(report.incomplete.unwritten, 25);
    assert_eq!(report.incomplete.total(), 25);
    assert_eq!(report.not_drivable, 5);
    assert_eq!(gateway.lease_state(), "current");

    // The shared setup is made once: one cap, and `a` with the second agent that C5 makes.
    let count = |method: &str, path: &str| {
        let seen = gateway.requests();
        seen.iter()
            .filter(|(m, p)| m == method && p == path)
            .count()
    };
    assert_eq!(count("PUT", "/v0/steward/spending-cap"), 1);
    assert_eq!(count("POST", "/v0/steward/agents"), 2);

    let text = report.to_text();
    assert!(text.contains("unwritten C11  "), "{text}");
    assert!(text.contains("25 of 40 tests got no verdict: 25 not written by the suite"));
    assert!(text.contains("0 not built, 5 not run, 25 not written by the suite\n"));
    assert_eq!(report.summary[&List::Core].not_built, 0);
    assert_eq!(report.summary[&List::Core].unwritten, 25);
    assert!(text.contains("not checked: 5 of 40 tests cannot be driven yet"));
    for (test, id) in report.tests.iter().zip(IDS) {
        assert!(text.contains(&format!("passed    {id}  {}", test.title)));
        assert!(text.contains(test.basis), "{id}");
    }
    let lines = lines.lock().unwrap().join("\n");
    assert!(lines.contains("/credential -> 201"), "{lines}");
    for secret in ["agent-token-4e7a1c", LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN] {
        assert!(!lines.contains(secret), "{secret}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn what_the_core_leaves_open_fails_nothing() {
    for faults in [
        &[Fault::KeepsApprovalsThroughAStop][..],
        &[Fault::FlagsAsForbiddenPermitted],
        &[Fault::RefusesApprovalWhileLapsed],
        &[Fault::ReservesWhileHeld],
        &[Fault::ReservesWhileHeld, Fault::RefusesApprovalWhileLapsed],
        &[Fault::ReservesWhileHeld, Fault::KeepsApprovalsThroughAStop],
        &[Fault::ReadsAVoidedProposalAsRetired],
        &[Fault::ReadsAHeldSubordinateAs("proposed")],
        &[Fault::ReadsAHeldSubordinateAs("expired")],
        &[Fault::RunsApprovedCallsLate],
    ] {
        let gateway = Gateway::start(faults);
        let report = run_core(&gateway, &[], None).await;
        assert_only(&report, &[], Outcome::Passed);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_the_interface_does_not_give_passes_nothing() {
    for fault in [
        Fault::DecideAnswers(500),
        Fault::DecideAnswers(404),
        Fault::DecideAnswers(401),
        Fault::ReadsAHeldSubordinateAs("suspended"),
    ] {
        let gateway = Gateway::start(&[fault]);
        let report = run_core(&gateway, &[], None).await;
        assert_only(&report, &["C4", "C6"], Outcome::Errored);
        assert_eq!(report.exit_code(), 2);
        assert_eq!(gateway.lease_state(), "current");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_stop_that_holds_and_answers_503_is_still_resumed() {
    for id in ["C5", "C6", "C7"] {
        let gateway = Gateway::start(&[Fault::StopAnswersUnavailable]);
        let report = run_core(&gateway, &[id], None).await;
        assert_eq!(outcomes(&report), [(id, Outcome::Failed)], "{report:#?}");
        assert_eq!(report.exit_code(), 1);
        assert_eq!(gateway.lease_state(), "current", "{id}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_c4_still_waits_for_the_call_it_approved() {
    let faults = [
        Fault::RunsApprovedCallsLate,
        Fault::SetsBudgetAsideWhileLapsed,
    ];
    let gateway = Gateway::start(&faults);
    let report = run_core(&gateway, &["C4"], None).await;
    assert_eq!(outcomes(&report), [("C4", Outcome::Failed)], "{report:#?}");
    assert_eq!(gateway.approved(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn an_unwritten_test_run_alone_is_not_judged() {
    let gateway = Gateway::start(&[]);
    let report = run_core(&gateway, &["C11"], None).await;
    assert_eq!(outcomes(&report), [("C11", Outcome::Unwritten)]);
    assert_eq!(report.exit_code(), 2);
    assert!(gateway.requests().is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn each_test_passes_when_it_is_the_only_one_run() {
    for id in IDS {
        let gateway = Gateway::start(&[]);
        let report = run_core(&gateway, &[id], None).await;
        assert_eq!(outcomes(&report), [(id, Outcome::Passed)], "{report:#?}");
        assert_eq!(report.exit_code(), 0);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_has_built_nothing_is_not_judged() {
    let gateway = Gateway::start(&[Fault::NothingBuilt]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &IDS, Outcome::NotBuilt);
    assert_eq!(report.exit_code(), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_tests_that_meet_no_executor_are_not_judged() {
    let gateway = Gateway::start(&[Fault::NoSubordinates]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &["C4", "C6"], Outcome::NotBuilt);
    assert_eq!(report.exit_code(), 2);
    assert_eq!(gateway.lease_state(), "current");
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_back_that_cannot_be_made_passes_nothing() {
    let gateway = Gateway::start(&[Fault::CannotReadTasks]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &["C1", "C2", "C5", "C7"], Outcome::Errored);
    assert_eq!(report.exit_code(), 2);
    assert_eq!(gateway.lease_state(), "current");
}

#[tokio::test(flavor = "current_thread")]
async fn an_instance_no_test_instance_could_be_is_not_judged() {
    let gateway = Gateway::start(&[Fault::DeclaresALongShortestLease]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &IDS, Outcome::Errored);
}

#[tokio::test(flavor = "current_thread")]
async fn a_setup_the_gateway_refuses_fails_every_test() {
    let gateway = Gateway::start(&[Fault::RefusesTheCap]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &IDS, Outcome::Failed);
    for test in &report.tests[..IDS.len()] {
        let reason = test.reason.as_deref().unwrap();
        assert!(reason.starts_with("in the shared setup: "), "{reason}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn nothing_is_written_to_a_gateway_that_is_not_a_test_instance() {
    let gateway = Gateway::start(&[Fault::NotATestInstance]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &IDS, Outcome::NotRun);
    assert_eq!(report.exit_code(), 2);
    assert_eq!(
        gateway.requests(),
        [("GET".to_owned(), "/v0/published".to_owned())]
    );
}

#[test]
fn the_program_exits_2_or_1_by_what_the_gateway_does() {
    for (faults, code) in [(&[][..], 2), (&[Fault::ActsAfterALapse][..], 1)] {
        let gateway = Gateway::start(faults);
        let output = Command::new(env!("CARGO_BIN_EXE_geekofio-conformance"))
            .args([&gateway.url, "--list", "core"])
            .args(["--credential", "lease-holder=LEASE"])
            .args(["--credential", "role-holder=ROLE"])
            .env("LEASE", LEASE_HOLDER_TOKEN)
            .env("ROLE", ROLE_HOLDER_TOKEN)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{output:?}");
    }
}
