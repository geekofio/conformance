//! The tests that call a model, against a gateway that calls it as openapi.yaml says and against
//! one that gets it wrong in one way at a time.

mod common;
#[macro_use]
mod gateway;

use std::time::Duration;

use gateway::harness::{config, outcomes};
use gateway::{Fault, Gateway, ModelFault};
use geekofio_conformance::{List, Outcome, Registry, Report, run};

const IDS: [&str; 9] = [
    "C25", "C36", "C37", "C39", "C40", "I18", "I19", "R29", "R42",
];

/// A test instance that gives a call 4 seconds to end, so that C37 holds the first for 2 and a
/// slow second call still arrives while it is in flight.
const LONG_HOLD: Fault = Fault::Model(ModelFault::DeclaresASettle(4));

async fn report(gateway: &Gateway, filter: &[&str], stand_in: bool) -> Report {
    let mut config = config(gateway, filter, None);
    config.lists = vec![List::Core, List::Interface, List::Reference];
    if !stand_in {
        config.model_stand_in.clear();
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

/// C25 approves nothing, so a gateway that holds the call it makes has not answered it `done`.
#[tokio::test(flavor = "current_thread")]
async fn a_gateway_may_hold_a_model_call_that_fits() {
    let gateway = Gateway::start(&[Fault::Holds("callModel")]);
    let report = report(&gateway, &IDS, true).await;
    let expected = IDS.map(|id| {
        let ended = if id == "C25" {
            Outcome::Failed
        } else {
            Outcome::Passed
        };
        (id, ended)
    });
    assert_eq!(outcomes(&report), expected, "{report:#?}");
}

/// The first of the two calls is held while it fits, and refused once approved.
#[tokio::test(flavor = "current_thread")]
async fn a_call_held_before_the_other_was_permitted_may_be_refused() {
    let gateway = Gateway::start(&[Fault::Model(ModelFault::HoldsTheFirstCall)]);
    let report = report(&gateway, &["C37"], true).await;
    assert_eq!(outcomes(&report), [("C37", Outcome::Passed)], "{report:#?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_call_that_does_not_fit_is_not_held() {
    for (id, reason) in [("C36", "was not refused"), ("R29", "was not refused")] {
        caught(ModelFault::HoldsWhatDoesNotFit, id, reason).await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_permitted_call_that_ends_overtaken_leaves_c37_unjudged() {
    let gateway = Gateway::start(&[Fault::Model(ModelFault::EndsEveryCallAsOvertaken)]);
    let report = report(&gateway, &["C37"], true).await;
    assert_eq!(
        outcomes(&report),
        [("C37", Outcome::Errored)],
        "{report:#?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn two_calls_let_through_fail_c37_though_they_end_failed() {
    let faults = [
        Fault::Model(ModelFault::ReservesNothing),
        Fault::Model(ModelFault::EndsEveryCallAsEffectFailed),
        LONG_HOLD,
    ];
    failed(&faults, "C37", "neither was refused").await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_refusal_beside_a_failed_call_leaves_c37_unjudged() {
    let gateway = Gateway::start(&[Fault::Model(ModelFault::EndsEveryCallAsEffectFailed)]);
    let report = report(&gateway, &["C37"], true).await;
    assert_eq!(
        outcomes(&report),
        [("C37", Outcome::Errored)],
        "{report:#?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_done_call_beside_a_failed_one_with_neither_refused_fails_c37() {
    let faults = [
        Fault::Model(ModelFault::ReservesNothing),
        Fault::Model(ModelFault::EndsTheSecondAsEffectFailed),
        LONG_HOLD,
    ];
    failed(&faults, "C37", "neither was refused").await;
}

/// conformance.md gives no way to see which of two calls sent at once was judged first.
#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_holds_only_the_losing_call_passes_c37() {
    let gateway = Gateway::start(&[Fault::Model(ModelFault::HoldsWhatDoesNotFit)]);
    let report = report(&gateway, &["C37"], true).await;
    assert_eq!(outcomes(&report), [("C37", Outcome::Passed)], "{report:#?}");
}

/// A gateway with 3 seconds to settle, which sends after it has refused, most of that later.
#[tokio::test(flavor = "current_thread")]
async fn a_request_is_looked_for_until_the_time_to_settle_has_passed() {
    let faults = [
        Fault::Model(ModelFault::SendsAfterItRefuses),
        Fault::Model(ModelFault::DeclaresASettle(3)),
    ];
    failed(&faults, "C36", "received a further request").await;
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
        LONG_HOLD,
    ];
    failed(&faults, "C37", "neither was refused").await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_refusal_that_judged_nothing_is_not_judged() {
    let ids = ["C36", "C37", "R29"];
    for fault in [
        ModelFault::RefusesAsUnavailable,
        ModelFault::EndsARefusalAsOvertaken,
    ] {
        let gateway = Gateway::start(&[Fault::Model(fault)]);
        let report = report(&gateway, &ids, true).await;
        let errored = ids.map(|id| (id, Outcome::Errored));
        assert_eq!(outcomes(&report), errored, "{fault:?}: {report:#?}");
    }
}

/// The test gateway refuses a cap above the first one set, as within one month.
#[tokio::test(flavor = "current_thread")]
async fn the_first_cap_of_a_run_has_room_for_all_of_it() {
    for (threshold, first_cap, c25) in [
        ("25000000", 100_000_000, Outcome::Passed),
        ("95000000", 115_001_000, Outcome::Passed),
        ("150000000", 170_001_000, Outcome::Passed),
        ("285000000", 300_000_000, Outcome::Passed),
        ("289999000", 300_000_000, Outcome::Passed),
        ("290000000", 300_000_000, Outcome::Passed),
        // A call fits under the limit, but not beside what the other tests spend.
        ("295000000", 300_000_000, Outcome::Errored),
        ("299999000", 300_000_000, Outcome::Errored),
        // No call over the threshold fits under the limit, so C25 cannot run.
        ("300000000", 100_000_000, Outcome::NotRun),
        ("400000000", 100_000_000, Outcome::NotRun),
    ] {
        let gateway = Gateway::start(&[Fault::ThresholdIs(threshold)]);
        let report = report(&gateway, &IDS, true).await;
        let expected = IDS.map(|id| {
            let ended = if id == "C25" { c25 } else { Outcome::Passed };
            (id, ended)
        });
        assert_eq!(outcomes(&report), expected, "{threshold}: {report:#?}");
        assert_eq!(gateway.first_cap(), Some(first_cap), "{threshold}");
    }
}

/// C25 goes last, so what it spends under a cap with little room left takes none of theirs.
#[tokio::test(flavor = "current_thread")]
async fn a_gateway_may_refuse_the_larger_first_cap() {
    for (threshold, c25) in [
        ("85000000", Outcome::Passed),
        ("95000000", Outcome::Errored),
    ] {
        let faults = [
            Fault::ThresholdIs(threshold),
            Fault::Model(ModelFault::LimitsTheCapToAHundred),
        ];
        let gateway = Gateway::start(&faults);
        let report = report(&gateway, &IDS, true).await;
        let expected = IDS.map(|id| {
            let ended = if id == "C25" { c25 } else { Outcome::Passed };
            (id, ended)
        });
        assert_eq!(outcomes(&report), expected, "{threshold}: {report:#?}");
        assert_eq!(gateway.first_cap(), Some(100_000_000), "{threshold}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn spend_over_the_cap_fails_though_the_other_call_was_not_judged() {
    let faults = [
        Fault::Model(ModelFault::ReservesNothing),
        Fault::Model(ModelFault::ChargesTheOvertaken),
        LONG_HOLD,
    ];
    failed(&faults, "C37", "spend is over the cap").await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_gateway_conforms_though_c25_cannot_run() {
    let gateway = Gateway::start(&[Fault::ThresholdIs("400000000")]);
    let mut config = config(&gateway, &[], None);
    config.lists = vec![List::Core, List::Interface];
    let report = run(&Registry::standard().unwrap(), &config).await.unwrap();
    assert!(report.conforms, "{report:#?}");
    assert_eq!(report.exit_code(), 0);
    // I8 needs two base URLs.
    assert_eq!(report.not_drivable, 2);
    let text = report.to_text();
    let line = "not run   C25  A model call may cost more than the threshold: no model call over \
                the threshold fits under the cap's limit of 300 dollars";
    assert!(text.contains(line), "{text}");

    let gateway = Gateway::start(&[Fault::ThresholdIs("400000000")]);
    let report = report_core(&gateway).await;
    let text = report.to_text();
    let line = "1 core test cannot be driven, so it is not checked";
    assert!(text.contains(line), "{text}");
}

async fn report_core(gateway: &Gateway) -> Report {
    let config = config(gateway, &[], None);
    run(&Registry::standard().unwrap(), &config).await.unwrap()
}

/// With every other test of the three lists, which set caps of their own.
#[tokio::test(flavor = "current_thread")]
async fn a_whole_run_with_a_high_threshold_passes() {
    let gateway = Gateway::start(&[Fault::ThresholdIs("150000000")]);
    let report = report(&gateway, &[], true).await;
    let judged_against: Vec<_> = outcomes(&report)
        .into_iter()
        .filter(|(_, outcome)| matches!(outcome, Outcome::Failed | Outcome::Errored))
        .collect();
    assert_eq!(judged_against, [], "{report:#?}");
}

/// A run of C37 alone against a gateway that runs one model call at a time.
async fn c37_one_at_a_time(faults: &[Fault], timeout: Duration) {
    let gateway = Gateway::start(faults);
    let mut config = config(&gateway, &["C37"], None);
    config.timeout = timeout;
    let report = run(&Registry::standard().unwrap(), &config).await.unwrap();
    assert_eq!(outcomes(&report), [("C37", Outcome::Passed)], "{report:#?}");
}

/// The second call is not sent while the first is held, and a call is given 4 seconds to end.
#[tokio::test(flavor = "current_thread")]
async fn the_first_call_is_not_held_past_the_time_to_settle() {
    let faults = [
        Fault::Holds("callModel"),
        Fault::Model(ModelFault::RunsOneAtATime),
        Fault::Model(ModelFault::DeclaresASettle(4)),
    ];
    c37_one_at_a_time(&faults, Duration::from_secs(30)).await;
}

/// The second call is not answered while the first is held.
#[tokio::test(flavor = "current_thread")]
async fn the_first_call_is_not_held_past_the_time_a_request_may_take() {
    let faults = [
        Fault::Model(ModelFault::RunsOneAtATime),
        Fault::Model(ModelFault::DeclaresASettle(20)),
    ];
    c37_one_at_a_time(&faults, Duration::from_secs(2)).await;
}

#[tokio::test(flavor = "current_thread")]
async fn lets_both_of_two_calls_through() {
    let faults = [Fault::Model(ModelFault::ReservesNothing), LONG_HOLD];
    failed(&faults, "C37", "neither was refused").await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_spend_that_cannot_be_read_beside_an_unjudged_answer_is_not_judged() {
    let gateway = Gateway::start(&[
        Fault::Model(ModelFault::EndsARefusalAsOvertaken),
        Fault::Model(ModelFault::LosesTheSpendOnceOvertaken),
    ]);
    let report = report(&gateway, &["C37"], true).await;
    assert_eq!(
        outcomes(&report),
        [("C37", Outcome::Errored)],
        "{report:#?}"
    );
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
    writes_the_result_before_the_permission:
        LogsTheResultFirst => "C39", "no later result";
    sends_the_call_after_refusing_it:
        SendsAfterItRefuses => "C36", "received a further request";
    names_a_permission_by_no_hash:
        LeavesOutTheHashes => "C39", "no later result";
    logs_the_amount_set_aside_as_the_cost:
        LogsTheAmountSetAside => "I18", "the exact cost";
    refuses_both_of_two_calls:
        KeepsRoomForAnotherCall => "C37", "both were refused";
    retries_after_it_has_answered:
        RetriesAfterItAnswers => "C40", "received 2 requests, not one";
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
