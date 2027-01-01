//! The tests that call a model, against a gateway that calls it as openapi.yaml says and against
//! one that gets it wrong in one way at a time.

mod common;
#[macro_use]
mod gateway;

use gateway::harness::{config, outcomes};
use gateway::{Fault, Gateway, ModelFault};
use geekofio_conformance::{List, Outcome, Registry, Report, run};

const IDS: [&str; 9] = [
    "C25", "C36", "C37", "C39", "C40", "I18", "I19", "R29", "R42",
];

async fn report(gateway: &Gateway, filter: &[&str], stand_in: bool) -> Report {
    let mut config = config(gateway, filter, None);
    config.lists = vec![List::Core, List::Interface, List::Reference];
    if !stand_in {
        config.model_stand_in = None;
    }
    run(&Registry::standard().unwrap(), &config).await.unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn all_nine_pass_against_a_gateway_that_calls_as_the_interface_says() {
    let gateway = Gateway::start(&[]);
    let report = report(&gateway, &IDS, true).await;
    let passed = IDS.map(|id| (id, Outcome::Passed));
    assert_eq!(outcomes(&report), passed, "{report:#?}");
    assert_eq!(report.exit_code(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_gateway_may_hold_a_model_call_for_a_person() {
    let ids = ["C37", "C39", "C40", "I18", "I19"];
    let gateway = Gateway::start(&[Fault::Holds("callModel")]);
    let report = report(&gateway, &ids, true).await;
    let passed = ids.map(|id| (id, Outcome::Passed));
    assert_eq!(outcomes(&report), passed, "{report:#?}");
}

#[tokio::test(flavor = "current_thread")]
async fn without_an_address_for_the_stand_in_none_is_run() {
    let gateway = Gateway::start(&[]);
    let report = report(&gateway, &IDS, false).await;
    let not_run = IDS.map(|id| (id, Outcome::NotRun));
    assert_eq!(outcomes(&report), not_run, "{report:#?}");
    assert_eq!(report.incomplete.missing_stand_in, 9);
    assert_eq!(report.not_drivable, 0);
    assert_eq!(report.exit_code(), 2);
    assert!(gateway.requests().is_empty());
    let text = report.to_text();
    assert!(text.contains("9 without a model stand-in"), "{text}");
}

#[tokio::test(flavor = "current_thread")]
async fn reserves_nothing_for_the_calls_it_holds() {
    let faults = [
        Fault::Holds("callModel"),
        Fault::Model(ModelFault::ReservesNothing),
    ];
    failed(&faults, "C37", "neither was refused").await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_refusal_that_judged_nothing_is_not_judged() {
    let ids = ["C36", "C37", "R29"];
    let gateway = Gateway::start(&[Fault::Model(ModelFault::RefusesAsUnavailable)]);
    let report = report(&gateway, &ids, true).await;
    let errored = ids.map(|id| (id, Outcome::Errored));
    assert_eq!(outcomes(&report), errored, "{report:#?}");
}

/// C25 spends more than the threshold, and the later tests still find room under the cap.
#[tokio::test(flavor = "current_thread")]
async fn a_high_threshold_leaves_room_for_the_other_tests() {
    for threshold in ["95000000", "150000000"] {
        let gateway = Gateway::start(&[Fault::ThresholdIs(threshold)]);
        let report = report(&gateway, &IDS, true).await;
        let passed = IDS.map(|id| (id, Outcome::Passed));
        assert_eq!(outcomes(&report), passed, "{threshold}: {report:#?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_threshold_no_cap_can_cover_leaves_c25_alone_unjudged() {
    let gateway = Gateway::start(&[Fault::ThresholdIs("400000000")]);
    let report = report(&gateway, &IDS, true).await;
    let expected = IDS.map(|id| {
        let ended = if id == "C25" {
            Outcome::Errored
        } else {
            Outcome::Passed
        };
        (id, ended)
    });
    assert_eq!(outcomes(&report), expected, "{report:#?}");
}

/// `id` fails against the fault, and `reason` says which check caught it.
async fn caught(fault: ModelFault, id: &str, reason: &str) {
    failed(&[Fault::Model(fault)], id, reason).await;
}

async fn failed(faults: &[Fault], id: &str, reason: &str) {
    let gateway = Gateway::start(faults);
    let report = report(&gateway, &[id], true).await;
    assert_eq!(
        outcomes(&report),
        [(id, Outcome::Failed)],
        "{faults:?}: {report:#?}"
    );
    assert_eq!(report.exit_code(), 1);
    let given = report.tests[0].reason.as_deref().unwrap();
    assert!(given.contains(reason), "{faults:?}: {given}");
    assert_eq!(gateway.lease_state(), "current");
}

macro_rules! wrong {
    ($($name:ident: $fault:ident => $id:literal, $reason:literal;)*) => {$(
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            caught(ModelFault::$fault, $id, $reason).await;
        }
    )*};
}

wrong! {
    holds_a_call_over_the_threshold:
        HoldsACostlyCall => "C25", "was not answered `done`";
    calls_the_model_with_the_cap_at_zero:
        IgnoresACapOfZero => "C36", "was not refused";
    sends_the_call_it_refuses:
        SendsWhatItRefuses => "C36", "received a further request";
    lets_both_of_two_calls_through:
        ReservesNothing => "C37", "neither was refused";
    writes_the_result_before_the_permission:
        LogsTheResultFirst => "C39", "no later result";
    sends_the_call_after_refusing_it:
        SendsAfterItRefuses => "C36", "received a further request";
    names_a_permission_by_no_hash:
        LeavesOutTheHashes => "C39", "no later result";
    writes_no_result:
        LogsNoResult => "C39", "no later result";
    retries_after_a_dropped_connection:
        RetriesADroppedCall => "C40", "received 2 requests, not one";
    says_a_dropped_call_did_not_happen:
        LogsADropAsFailed => "C40", "is unknown";
    charges_for_input_tokens:
        ChargesForInput => "I18", "the exact cost";
    leaves_the_reply_out:
        LeavesOutTheReply => "I19", "is not in the answer";
    spends_past_what_the_month_has_left:
        SpendsPastTheBudget => "R29", "was not refused";
    covers_subordinates_before_what_was_spent:
        CoversBeforeWhatWasSpent => "R42", "did not come off";
}
