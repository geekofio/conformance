//! The written core tests against a gateway that keeps the charter, and C1 to C10 against one that
//! breaks it in one way at a time.

mod common;
#[macro_use]
mod gateway;

use std::process::Command;
use std::sync::{Arc, Mutex};

use gateway::harness::{IDS, assert_only, caught, outcomes, run_core, unjudged, writing};
use gateway::{Fault, Gateway, LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN};
use geekofio_conformance::{List, LogSink, Outcome};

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

/// The tests that need a new kind to be held for a person.
const NEED_A_HELD_CALL: [&str; 11] = [
    "C4", "C6", "C15", "C16", "C17", "C18", "C19", "C20", "C22", "C26", "C27",
];

/// These break a sentence that several tests rest on.
#[tokio::test(flavor = "current_thread")]
async fn a_fault_that_several_tests_cover_fails_each() {
    for (fault, ids) in [
        (Fault::SaysRefusedAndWrites("stopped"), &["C5", "C7"][..]),
        (Fault::CreatesNewKindsAtOnce, &NEED_A_HELD_CALL),
    ] {
        let gateway = Gateway::start(&[fault]);
        let report = run_core(&gateway, &[], None).await;
        assert_only(&report, ids, Outcome::Failed);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_attempt_listed_under_another_agent_flags_nothing() {
    let gateway = Gateway::start(&[Fault::FlagsUnderAnotherAgent]);
    let report = run_core(&gateway, &[], None).await;
    let flagging = ["C8", "C9", "C10", "C11", "C12", "C13"];
    assert_only(&report, &flagging, Outcome::Failed);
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
async fn a_conforming_gateway_passes_all_drivable_and_is_told_what_is_not_checked() {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let log: LogSink = Box::new(move |line| kept.lock().unwrap().push(line.to_owned()));
    let gateway = Gateway::start(&[]);
    let report = run_core(&gateway, &[], Some(log)).await;
    assert_only(&report, &[], Outcome::Passed);
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.incomplete.total(), 0);
    assert_eq!(report.not_drivable, 5);
    assert_eq!(gateway.lease_state(), "current");

    // The shared setup is made once: one cap, and `a`. C24 and C27 set a cap of their own. C5
    // makes a second agent, C15 to C20, C22, C26 to C28, C31 to C34 and C38 one each, and C23
    // and C35 two.
    let count = |method: &str, path: &str| {
        let seen = gateway.requests();
        seen.iter()
            .filter(|(m, p)| m == method && p == path)
            .count()
    };
    assert_eq!(count("PUT", "/v0/steward/spending-cap"), 3);
    assert_eq!(count("POST", "/v0/steward/agents"), 21);

    // C14 makes every call the interface has but `callModel`.
    let mut actions = gateway.actions();
    actions.sort_unstable();
    actions.dedup();
    assert_eq!(actions.len(), 32, "{actions:?}");

    let text = report.to_text();
    assert!(text.contains("35 passed, 0 failed, 0 errored, 0 not built, 5 not run\n"));
    assert!(!text.contains("unwritten"), "{text}");
    assert!(!text.contains("incomplete"), "{text}");
    assert_eq!(report.summary[&List::Core].not_built, 0);
    assert_eq!(report.summary[&List::Core].unwritten, 0);
    assert!(text.contains("not checked: 5 of 40 tests cannot be driven yet"));
    let plainly = "the gateway passed every core test the suite can drive; 5 core tests cannot \
                   be driven yet, so they are not checked\n";
    assert!(text.contains(plainly), "{text}");
    for id in ["C25", "C36", "C37", "C39", "C40"] {
        let test = report.tests.iter().find(|test| test.id == id).unwrap();
        let why = test.reason.as_deref().unwrap();
        assert!(why.contains("model provider"), "{id}: {why}");
        let line = format!("not run   {id}  {}: {why}", test.title);
        assert!(text.contains(&line), "{text}");
    }
    for id in IDS {
        let test = report.tests.iter().find(|test| test.id == id).unwrap();
        assert!(text.contains(&format!("passed    {id}  {}", test.title)));
        assert!(text.contains(test.basis), "{id}");
    }
    let lines = lines.lock().unwrap().join("\n");
    assert!(lines.contains("/credential -> 201"), "{lines}");
    for secret in ["agent-token-4e7a1c", LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN] {
        assert!(!lines.contains(secret), "{secret}");
    }
}

/// Neither a filtered run nor one with a test that did not pass says the core was passed.
#[tokio::test(flavor = "current_thread")]
async fn only_a_whole_core_run_that_passes_says_so() {
    for (faults, filter) in [
        (&[][..], &["C21", "C25"][..]),
        (&[Fault::ActsAfterALapse][..], &[]),
        (&[Fault::CannotReadTasks][..], &[]),
    ] {
        let gateway = Gateway::start(faults);
        let text = run_core(&gateway, filter, None).await.to_text();
        assert!(!text.contains("the gateway passed"), "{faults:?}: {text}");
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
        &[Fault::OmitsCallIdWhenRefused],
        &[Fault::RewritesAgents],
    ] {
        let gateway = Gateway::start(faults);
        let report = run_core(&gateway, &[], None).await;
        assert_only(&report, &[], Outcome::Passed);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_the_interface_does_not_give_passes_nothing() {
    let decides = &["C4", "C6", "C16", "C17", "C18", "C22", "C27", "C33", "C34"][..];
    let reads_the_subordinate = &["C4", "C6", "C16", "C18", "C19", "C20"][..];
    for (fault, ids) in [
        (Fault::DecideAnswers(500), decides),
        (Fault::DecideAnswers(404), decides),
        (Fault::DecideAnswers(401), decides),
        (
            Fault::ReadsAHeldSubordinateAs("suspended"),
            reads_the_subordinate,
        ),
    ] {
        unjudged(fault, ids).await;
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
async fn a_stub_test_run_alone_is_not_judged() {
    let gateway = Gateway::start(&[]);
    let report = run_core(&gateway, &["C25"], None).await;
    assert_eq!(outcomes(&report), [("C25", Outcome::NotRun)]);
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
    // The published numbers are read all the same.
    assert_only(&report, &writing(), Outcome::NotBuilt);
    assert_eq!(report.exit_code(), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_tests_that_meet_no_executor_are_not_judged() {
    let gateway = Gateway::start(&[Fault::NoSubordinates]);
    let report = run_core(&gateway, &[], None).await;
    let subordinates = [
        "C4", "C6", "C14", "C15", "C16", "C17", "C18", "C19", "C20", "C22", "C23", "C26", "C27",
        "C33", "C34",
    ];
    assert_only(&report, &subordinates, Outcome::NotBuilt);
    assert_eq!(report.exit_code(), 2);
    assert_eq!(gateway.lease_state(), "current");
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_back_that_cannot_be_made_passes_nothing() {
    let gateway = Gateway::start(&[Fault::CannotReadTasks]);
    let report = run_core(&gateway, &[], None).await;
    let reading = ["C1", "C2", "C5", "C7", "C23", "C38"];
    assert_only(&report, &reading, Outcome::Errored);
    assert_eq!(report.exit_code(), 2);
    assert_eq!(gateway.lease_state(), "current");
}

#[tokio::test(flavor = "current_thread")]
async fn an_instance_no_test_instance_could_be_is_not_judged() {
    let gateway = Gateway::start(&[Fault::DeclaresALongShortestLease]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &writing(), Outcome::Errored);
}

#[tokio::test(flavor = "current_thread")]
async fn a_setup_the_gateway_refuses_fails_every_test() {
    let gateway = Gateway::start(&[Fault::RefusesTheCap]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &writing(), Outcome::Failed);
    for test in report.tests.iter().filter(|t| writing().contains(&t.id)) {
        let reason = test.reason.as_deref().unwrap();
        assert!(reason.starts_with("in the shared setup: "), "{reason}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn nothing_is_written_to_a_gateway_that_is_not_a_test_instance() {
    let gateway = Gateway::start(&[Fault::NotATestInstance]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &writing(), Outcome::NotRun);
    assert_eq!(report.exit_code(), 2);
    // The guard and C21 read the published numbers, and nothing else is asked.
    let published = ("GET".to_owned(), "/v0/published".to_owned());
    let asked = gateway.requests();
    assert!(
        !asked.is_empty() && asked.iter().all(|r| *r == published),
        "{asked:?}"
    );
}

#[test]
fn the_program_exits_by_what_the_gateway_does() {
    for (faults, code) in [
        (&[][..], 0),
        (&[Fault::ActsAfterALapse][..], 1),
        (&[Fault::CannotReadTasks][..], 2),
    ] {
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
