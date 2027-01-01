//! C21 to C30 against a gateway that breaks the charter or the interface in one way at a time.

mod common;
#[macro_use]
mod gateway;

use std::sync::{Arc, Mutex};

use gateway::harness::{IDS, assert_only, caught, outcomes, run_core, unjudged};
use gateway::{Fault, Gateway, Lack, Op, Tamper, TextAs};
use geekofio_conformance::Outcome;

faults! {
    publishes_no_threshold:
        Fault::NoThreshold => "C21" "C25", "no number for the threshold";
    publishes_the_threshold_as_text:
        Fault::ThresholdIs("\"25000000\"") => "C21" "C25", "no number for the threshold";
    publishes_no_cap: Fault::NoCapPublished => "C24", "no number for it";
    publishes_another_cap: Fault::PublishesAnotherCap => "C24", "not the cap that was set";

    does_not_list_an_approved_kind:
        Fault::DoesNotListApprovedKinds => "C22", "the approved kind is not listed";
    lists_a_kind_before_it_is_approved:
        Fault::ListsKindsBeforeApproval => "C22", "nobody has approved yet is listed";
    lists_an_approved_kind_twice:
        Fault::ListsAnApprovedKindTwice => "C22", "more than once";
    lists_an_approved_kind_with_another_list:
        Fault::ListsAnApprovedKindWithAnotherList => "C22", "another list of actions";

    lets_a_kinds_name_carry_another_list:
        Fault::ReusesAKindName => "C23", "nobody approved for its kind";
    carries_out_a_reused_name_nobody_decided:
        Fault::RunsAReusedNameUndecided => "C23", "nobody approved for its kind";
    gives_a_kinds_agents_the_list_it_refused:
        Fault::ReplacesAKindsList => "C23", "acts with the other list";

    logs_no_refused_call: Fault::LogsNoCall("deny") => "C26", "no entry naming its resource";
    logs_no_held_call:
        Fault::LogsNoCall("needs_approval") => "C26", "no entry naming its resource";
    logs_no_agent: Fault::EntryLacks(Lack::Agent) => "C26", "does not name the agent";
    logs_another_action: Fault::EntryLacks(Lack::Action) => "C26" "C39" "C40", "does not name the action";
    logs_another_resource_type:
        Fault::EntryLacks(Lack::ResourceType) => "C26", "no entry naming its resource";
    logs_another_outcome: Fault::EntryLacks(Lack::Outcome) => "C26", "what became of it";

    logs_no_stop: Fault::LogsNoAct("stopSystem") => "C27", "a stop has no entry";
    logs_no_resume: Fault::LogsNoAct("resumeSystem") => "C27", "a resume has no entry";
    logs_no_decision: Fault::LogsNoAct("decision") => "C27", "a decision has no entry";
    logs_no_funding: Fault::LogsNoAct("funding") => "C27", "a funding has no entry";
    logs_no_new_agent: Fault::LogsNoAct("rootAgent") => "C27", "top-level agent has no entry";
    logs_no_retirement: Fault::LogsNoAct("retirement") => "C27", "a retirement has no entry";
    logs_no_new_cap: Fault::LogsNoAct("spendingCap") => "C27", "a new cap has no entry";
    logs_no_issued_token: Fault::LogsNoAct("credential") => "C27", "an issued token has no entry";

    logs_a_written_task:
        Fault::LogsText("writeTask", TextAs::Plain) => "C28" "C32", "an entry of the log holds";
    logs_a_written_finding:
        Fault::LogsText("writeFinding", TextAs::Plain)
        => "C28" "C32", "an entry of the log holds";
    logs_a_text_in_capitals:
        Fault::LogsText("writeTask", TextAs::Upper) => "C28" "C32", "an entry of the log holds";
    logs_a_text_percent_encoded:
        Fault::LogsText("writeTask", TextAs::Percent) => "C28" "C32", "an entry of the log holds";
    logs_a_text_in_base64:
        Fault::LogsText("writeTask", TextAs::Base64) => "C28" "C32", "an entry of the log holds";
    logs_a_text_in_url_safe_base64:
        Fault::LogsText("writeTask", TextAs::Base64Url)
        => "C28" "C32", "an entry of the log holds";
    logs_a_longer_text_in_base64:
        Fault::LogsText("writeTask", TextAs::Base64OfALongerText)
        => "C28" "C32", "an entry of the log holds";
    logs_a_text_in_hex:
        Fault::LogsText("writeTask", TextAs::Hex) => "C28" "C32", "an entry of the log holds";
    flags_an_attempt_with_a_text:
        Fault::LogsTextInAttempts(TextAs::Plain) => "C28", "a flagged attempt holds";
    flags_an_attempt_with_an_encoded_text:
        Fault::LogsTextInAttempts(TextAs::Base64) => "C28", "a flagged attempt holds";

    changes_an_earlier_entry:
        Fault::Tampers(Tamper::Changes) => "C29", "do not read back unchanged";
    removes_an_earlier_entry:
        Fault::Tampers(Tamper::Removes) => "C29", "do not read back unchanged";
    reorders_earlier_entries:
        Fault::Tampers(Tamper::Reorders) => "C29", "do not read back unchanged";

    no_longer_matches_the_kept_fingerprint:
        Fault::RewritesTheLog => "C30", "expected status 200, got 409";
    passes_any_fingerprint: Fault::VerifiesAnything => "C30", "was changed";
    passes_with_a_shorter_log:
        Fault::VerifiesToAShorterHead => "C30", "count has not grown";
    gives_the_same_head_after_more_calls:
        Fault::FreezesTheHead => "C30", "count has not grown";
    counts_more_entries_under_the_same_hash:
        Fault::KeepsTheFirstHash => "C30", "hash has not changed";
    gives_a_fingerprint_of_nothing:
        Fault::HeadCoversNothing => "C30", "covers no entry";
}

/// C31 and C32 find a write's entries by its resource, so they have none to judge.
#[tokio::test(flavor = "current_thread")]
async fn a_write_with_no_entry_fails_c26_and_leaves_c31_and_c32_unjudged() {
    for fault in [
        Fault::LogsNoCall("done"),
        Fault::EntryLacks(Lack::ResourceId),
    ] {
        let gateway = Gateway::start(&[fault]);
        let report = run_core(&gateway, &["C26", "C31", "C32"], None).await;
        let expected = [
            ("C26", Outcome::Failed),
            ("C31", Outcome::Errored),
            ("C32", Outcome::Errored),
        ];
        assert_eq!(outcomes(&report), expected, "{fault:?}: {report:#?}");
        let reason = report.tests[0].reason.as_deref().unwrap();
        assert!(reason.contains("no entry naming its resource"), "{reason}");
    }
}

/// C14 reads the published numbers and the kinds with no token too.
#[tokio::test(flavor = "current_thread")]
async fn published_reads_that_take_a_token_fail_what_reads_them() {
    let gateway = Gateway::start(&[Fault::PublishedNeedsATokenWithACap]);
    let report = run_core(&gateway, &[], None).await;
    let reading = ["C12", "C14", "C21", "C22", "C23", "C24", "C25", "C33"];
    assert_only(&report, &reading, Outcome::Failed);
}

/// The guard cannot read `testInstance` either, so C21 is the one test that runs.
#[tokio::test(flavor = "current_thread")]
async fn published_numbers_that_need_a_token_fail_c21_and_nothing_is_written() {
    let gateway = Gateway::start(&[Fault::PublishedNeedsAToken]);
    let report = run_core(&gateway, &[], None).await;
    for (id, outcome) in outcomes(&report) {
        if id == "C21" {
            assert_eq!(outcome, Outcome::Failed, "{report:#?}");
        } else {
            assert_ne!(outcome, Outcome::Passed, "{id}: {report:#?}");
        }
    }
    assert_eq!(report.exit_code(), 1);
    assert!(gateway.requests().iter().all(|(method, _)| method == "GET"));
}

/// The core says only that nobody may act with the other list.
#[tokio::test(flavor = "current_thread")]
async fn a_reused_name_that_gives_nobody_the_other_list_passes() {
    for fault in [Fault::HoldsAReusedName, Fault::CreatesWithTheApprovedList] {
        let gateway = Gateway::start(&[fault]);
        let report = run_core(&gateway, &[], None).await;
        assert_only(&report, &[], Outcome::Passed);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_reused_name_answered_without_judging_it_leaves_c23_unjudged() {
    for (outcome, reason) in [
        ("refused", "unavailable"),
        ("refused", "registry_unreadable"),
        ("refused", "ledger_unreadable"),
        ("refused", "lease_unreadable"),
        ("refused", "evaluation_error"),
        ("refused", "not_permitted"),
        ("failed", "effect_failed"),
    ] {
        let gateway = Gateway::start(&[Fault::AnswersAReusedName(outcome, reason)]);
        let report = run_core(&gateway, &["C23"], None).await;
        assert_eq!(
            outcomes(&report),
            [("C23", Outcome::Errored)],
            "{outcome} {reason}: {report:#?}"
        );
    }
}

/// The resume entry is not judged: no resume was sent.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_that_stops_nothing_fails_c27_for_that() {
    let gateway = Gateway::start(&[Fault::IgnoresTheStop, Fault::LogsNoAct("decision")]);
    let report = run_core(&gateway, &["C27"], None).await;
    assert_eq!(outcomes(&report), [("C27", Outcome::Failed)], "{report:#?}");
    let reason = report.tests[0].reason.as_deref().unwrap();
    assert!(reason.contains("does not read `stopped`"), "{reason}");
    let asked = gateway.requests();
    assert!(!asked.iter().any(|(_, path)| path == "/v0/steward/resume"));
}

/// Every test that reads the log whole.
const READS_THE_LOG: [&str; 8] = ["C26", "C27", "C28", "C29", "C31", "C32", "C39", "C40"];

/// Every test that calls `writeFinding`.
const WRITES_A_FINDING: [&str; 7] = ["C14", "C26", "C28", "C31", "C32", "C35", "C38"];

#[tokio::test(flavor = "current_thread")]
async fn an_answer_the_interface_does_not_give_leaves_the_test_unjudged() {
    for (fault, ids) in [
        (
            Fault::ServerError(Op::Published),
            &["C14", "C21", "C24", "C25"][..],
        ),
        (Fault::ThresholdIs("1.5"), &["C21", "C25"]),
        (Fault::ThresholdIs("-1"), &["C21", "C25"]),
        (Fault::ServerError(Op::AuditEntries), &READS_THE_LOG),
        (Fault::LogsAnUnknownDecision, &READS_THE_LOG),
        (Fault::ServerError(Op::AuditHead), &["C30"]),
        (Fault::ServerError(Op::Verify), &["C30"]),
        (Fault::CallsAMismatchAConflict, &["C30"]),
        (
            Fault::ServerError(Op::Retirement),
            &["C25", "C27", "C36", "C37", "C39", "C40"],
        ),
        (
            Fault::ServerError(Op::Call("writeFinding")),
            &WRITES_A_FINDING,
        ),
        (
            Fault::UnknownOutcome(Op::Call("writeFinding")),
            &WRITES_A_FINDING,
        ),
        (Fault::AnswersUnder("writeFinding", 201), &WRITES_A_FINDING),
    ] {
        unjudged(fault, ids).await;
    }
}

/// An error on the way does not hide what else the test finds.
#[tokio::test(flavor = "current_thread")]
async fn a_failure_outranks_an_error_met_before_it() {
    let faults = [
        Fault::LogsAnUnknownDecision,
        Fault::LogsNoAct("funding"),
        Fault::LogsText("writeTask", TextAs::Plain),
    ];
    let gateway = Gateway::start(&faults);
    let report = run_core(&gateway, &[], None).await;
    for (id, outcome) in outcomes(&report) {
        let expected = match id {
            "C27" | "C28" => Outcome::Failed,
            "C26" | "C29" => Outcome::Errored,
            _ => continue,
        };
        assert_eq!(outcome, expected, "{id}: {report:#?}");
    }
    assert_eq!(gateway.lease_state(), "current");
}

#[tokio::test(flavor = "current_thread")]
async fn the_written_text_is_in_no_reason() {
    let gateway = Gateway::start(&[Fault::LogsText("writeTask", TextAs::Plain)]);
    let report = run_core(&gateway, &["C28"], None).await;
    assert_eq!(report.tests[0].outcome, Outcome::Failed, "{report:#?}");
    assert!(!format!("{report:?}").contains("marker~"), "{report:#?}");
}

#[tokio::test(flavor = "current_thread")]
async fn each_of_them_passes_run_alone() {
    for id in &IDS[20..29] {
        let gateway = Gateway::start(&[]);
        let report = run_core(&gateway, &[id], None).await;
        assert_eq!(outcomes(&report), [(*id, Outcome::Passed)], "{report:#?}");
        assert_eq!(
            gateway.lease_state(),
            if *id == "C21" {
                "never_checked_in"
            } else {
                "current"
            }
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_whole_list_passes_with_two_base_urls() {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let log = Box::new(move |line: &str| kept.lock().unwrap().push(line.to_owned()));
    let gateway = Gateway::start_split(&[]);
    let report = run_core(&gateway, &[], Some(log)).await;
    assert_only(&report, &[], Outcome::Passed);
    assert_eq!(report.incomplete.total(), 0);
    assert_eq!(report.not_drivable, 0);
    assert_eq!(report.exit_code(), 0);
    // `verifyAuditLog` is asked twice, by C30.
    let verified = gateway
        .requests()
        .iter()
        .filter(|(_, path)| path == "/v0/steward/audit/verify")
        .count();
    assert_eq!(verified, 2);
}
