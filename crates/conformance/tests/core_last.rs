//! C31 to C35 and C38 against a gateway that breaks the charter or the interface in one way at a
//! time.

mod common;
#[macro_use]
mod gateway;

use std::sync::{Arc, Mutex};

use gateway::harness::{outcomes, run_core, unjudged};
use gateway::{
    Draws, Encoding, Fault, Funding, Gateway, Misread, Op, Overdraft, Print, TextAs, Variant,
};
use geekofio_conformance::Outcome;

const NEW: [&str; 6] = ["C31", "C32", "C33", "C34", "C35", "C38"];

/// Every test that reads the entries of a written text.
const READS_ENTRIES: [&str; 6] = ["C26", "C27", "C28", "C29", "C31", "C32"];
/// A subordinate over budget is asked for by C33 alone, or a conforming run would refuse it.
const OVER_BUDGET: [&str; 2] = ["C33", "C34"];
/// Every test that asks to fund.
const FUNDS: [&str; 3] = ["C9", "C14", "C34"];
/// Every test that writes or reads a task or a finding.
const WRITES: [&str; 14] = [
    "C1", "C2", "C5", "C7", "C14", "C23", "C26", "C28", "C29", "C30", "C31", "C32", "C35", "C38",
];
/// Every test that has a subordinate created, or reads the budget of one that asked.
const CREATES: [&str; 6] = ["C17", "C18", "C22", "C23", "C33", "C34"];

faults_among! {
    READS_ENTRIES:
    gives_one_text_one_fingerprint:
        Fault::Prints(Print::SameForAText) => "C31", "share a fingerprint";
    keys_fingerprints_by_resource:
        Fault::Prints(Print::SameAtOneResource) => "C31", "share a fingerprint";
    holds_a_second_hash_that_repeats:
        Fault::Prints(Print::BesideAShared) => "C31", "share a fingerprint";
    fingerprints_with_a_plain_sha_256:
        Fault::Prints(Print::PlainSha256) => "C31" "C32", "share a fingerprint";
}

faults_among! {
    OVER_BUDGET:
    finds_room_in_the_allowance:
        Fault::OverBudget(Overdraft::AgainstTheAllowance) => "C33", "was to be `over_budget`";
    checks_no_budget:
        Fault::OverBudget(Overdraft::Unchecked) => "C33", "was to be `over_budget`, and is `held`";
    holds_a_new_kind_over_budget:
        Fault::OverBudget(Overdraft::HoldsANewKind) => "C33", "and is `held`";
    calls_over_budget_not_permitted:
        Fault::OverBudget(Overdraft::NotPermitted) => "C33", "refused with `not_permitted`";
    creates_what_it_refused_over_budget:
        Fault::OverBudget(Overdraft::Creates) => "C33", "over budget appears";
    charges_for_what_it_refused_over_budget:
        Fault::OverBudget(Overdraft::Charges) => "C33", "moved the parent's budget";
    lists_the_kind_it_refused_over_budget:
        Fault::OverBudget(Overdraft::ListsTheKind) => "C33", "kind is listed";
}

faults_among! {
    CREATES:
    draws_nothing_for_a_subordinate:
        Fault::Draws(Draws::Nothing) => "C33" "C17", "did not come out of what it has left";
    draws_only_for_a_held_creation:
        Fault::Draws(Draws::OnlyWhenHeld) => "C33", "did not come out of what it has left";
}

faults_among! {
    FUNDS:
    funds_out_of_nothing:
        Fault::Funds(Funding::CreatesMoney) => "C34", "that much less left";
    takes_more_than_it_gives:
        Fault::Funds(Funding::DestroysMoney) => "C34", "that much less left";
    says_funded_and_moves_nothing:
        Fault::Funds(Funding::MovesNothing) => "C34", "allowance did not gain";
    funds_an_allowance_with_nothing_to_spend:
        Fault::Funds(Funding::LeavesNothingToSpend) => "C34", "has left did not gain";
    raises_the_parents_allowance:
        Fault::Funds(Funding::RaisesTheParentsAllowance) => "C34", "parent's allowance";
    refuses_a_funding_within_budget:
        Fault::Funds(Funding::Refused(403, "not_permitted")) => "C34", "was not carried out";
}

faults_among! {
    WRITES:
    carries_out_an_action_outside_the_kind:
        Fault::ActsOutsideItsKind("writeFinding") => "C35", "was not refused as `not_permitted`";
    says_not_permitted_and_writes:
        Fault::SaysNotPermittedAndWrites("writeFinding") => "C35", "can be read back";
    calls_outside_the_kind_forbidden:
        Fault::RefusesOutsideTheKindAs(403, "forbidden_action")
        => "C35", "was not refused as `not_permitted`";

    reads_back_another_text:
        Fault::Reads(Misread::AnotherText) => "C38", "other than what was written";
    reads_back_no_text: Fault::Reads(Misread::Null) => "C38", "other than what was written";
    reads_back_another_version:
        Fault::Reads(Misread::AnotherVersion) => "C38", "another version";
    says_done_and_writes_nothing:
        Fault::Reads(Misread::Dropped) => "C38", "cannot be read back";
    keeps_the_first_write:
        Fault::Reads(Misread::KeepsTheFirst) => "C38", "other than what was written";
    writes_only_once_the_agent_reads_its_call:
        Fault::Reads(Misread::OnlyOnceTheCallIsRead) => "C38", "cannot be read back";
}

/// Each variant in each encoding, beside a sound fingerprint. In lower-case hex it is shaped
/// like a fingerprint and repeats, so C31 sees it too.
#[tokio::test(flavor = "current_thread")]
async fn a_plain_sha_256_of_any_variant_fails_c32() {
    for variant in [
        Variant::Text,
        Variant::Newline,
        Variant::Lower,
        Variant::Upper,
        Variant::Json,
    ] {
        for encoding in [
            Encoding::Hex,
            Encoding::UpperHex,
            Encoding::Base64,
            Encoding::Base64Url,
        ] {
            let gateway = Gateway::start(&[Fault::LogsSha256(variant, encoding)]);
            let report = run_core(&gateway, &["C31", "C32"], None).await;
            let shaped = matches!(encoding, Encoding::Hex | Encoding::UpperHex);
            for (id, outcome) in outcomes(&report) {
                let fails = id == "C32" || (id == "C31" && shaped);
                let expected = if fails {
                    Outcome::Failed
                } else {
                    Outcome::Passed
                };
                assert_eq!(outcome, expected, "{variant:?} {encoding:?}: {report:#?}");
            }
        }
    }
}

/// The text itself, in an entry. C28 looks for it too.
#[tokio::test(flavor = "current_thread")]
async fn a_text_in_an_entry_fails_c32_and_c28() {
    for action in ["writeTask", "writeFinding"] {
        let fault = Fault::LogsText(action, gateway::TextAs::Plain);
        let gateway = Gateway::start(&[fault]);
        let report = run_core(&gateway, &READS_ENTRIES, None).await;
        for (id, outcome) in outcomes(&report) {
            let expected = if ["C28", "C32"].contains(&id) {
                Outcome::Failed
            } else {
                Outcome::Passed
            };
            assert_eq!(outcome, expected, "{action} {id}: {report:#?}");
        }
        let shown = format!("{report:?}");
        assert!(!shown.contains("Maybe~"), "{shown}");
    }
}

/// The read of C38 and an entry that holds it both carry the text.
#[tokio::test(flavor = "current_thread")]
async fn the_written_text_is_masked_in_the_log() {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let log = Box::new(move |line: &str| kept.lock().unwrap().push(line.to_owned()));
    let fault = Fault::LogsText("writeTask", TextAs::Plain);
    let gateway = Gateway::start(&[fault]);
    let report = run_core(&gateway, &["C32", "C38"], Some(log)).await;
    let shown = format!("{report:?}{}", lines.lock().unwrap().join("\n"));
    assert!(shown.contains(r#""body":"[redacted]""#), "{shown}");
    assert!(!shown.contains("body withheld: it holds"), "{shown}");
    assert!(!shown.to_lowercase().contains("maybe~"), "{shown}");
}

/// C28's marker is in answers that C28 does not search and later tests log.
async fn marker_is_in_no_output(form: TextAs, filter: &[&str]) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let log = Box::new(move |line: &str| kept.lock().unwrap().push(line.to_owned()));
    let gateway = Gateway::start(&[Fault::EchoesTheMarker(form)]);
    let report = run_core(&gateway, filter, Some(log)).await;
    for (id, outcome) in outcomes(&report) {
        let stub = ["C25", "C36", "C37", "C39", "C40"].contains(&id);
        let expected = if stub {
            Outcome::NotRun
        } else {
            Outcome::Passed
        };
        assert_eq!(outcome, expected, "{id}: {report:#?}");
    }

    let lines = lines.lock().unwrap().join("\n");
    let withheld = "body withheld: it holds a written text that cannot be masked, ";
    for test in ["C29", "C30"] {
        let of = |start: &str| {
            let start = format!("{test}: {start}");
            lines
                .lines()
                .filter_map(|line| line.strip_prefix(&start))
                .collect::<Vec<_>>()
        };
        if form == TextAs::MixedCase {
            let lengths = of(withheld);
            assert!(!lengths.is_empty(), "{lines}");
            for length in lengths {
                let bytes = length
                    .strip_suffix(" bytes")
                    .and_then(|n| n.parse::<usize>().ok());
                assert!(bytes > Some(0), "{length}");
            }
        } else {
            let masked = of("body: ").iter().any(|body| body.contains("[redacted]"));
            assert!(masked && of(withheld).is_empty(), "{form:?}: {lines}");
        }
    }
    let marker = gateway.marker().unwrap();
    let json = report.to_json().unwrap();
    let shown = format!("{report:?}{json}{}{lines}", report.to_text());
    // The random end of the marker, which each written form of the whole holds in some way.
    let end = &marker[marker.len() - 32..];
    let hex: String = end.bytes().map(|b| format!("{b:02x}")).collect();
    assert!(!shown.to_lowercase().contains(end), "{form:?}");
    assert!(!shown.to_lowercase().contains(&hex), "{form:?}");
    let echoed = gateway.echoed(form).unwrap();
    assert!(!shown.contains(&echoed), "{form:?}: {echoed}");
}

#[tokio::test(flavor = "current_thread")]
async fn an_echoed_marker_is_in_no_output_of_a_full_run() {
    marker_is_in_no_output(TextAs::Plain, &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_echoed_marker_is_in_no_output_in_any_form() {
    for form in [
        TextAs::Upper,
        TextAs::Percent,
        TextAs::Base64,
        TextAs::Base64Url,
        TextAs::Base64OfALongerText,
        TextAs::Hex,
        TextAs::MixedCase,
    ] {
        marker_is_in_no_output(form, &["C28", "C29", "C30"]).await;
    }
}

/// The listed action is refused to the agent whose kind lists it. The tests that need a finding
/// written cannot tell.
#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_refuses_the_listed_action_too_fails_c35() {
    let gateway = Gateway::start(&[Fault::RefusesAListed("writeFinding")]);
    let report = run_core(&gateway, &WRITES, None).await;
    for (id, outcome) in outcomes(&report) {
        let expected = match id {
            "C35" => Outcome::Failed,
            "C28" | "C31" | "C32" | "C38" => Outcome::Errored,
            _ => Outcome::Passed,
        };
        assert_eq!(outcome, expected, "{id}: {report:#?}");
    }
}

/// A held or `allowed` call that a test needs done is approved and waited for.
#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_holds_or_delays_what_the_tests_need_passes_them() {
    for fault in [
        Fault::Holds("writeTask"),
        Fault::Holds("writeFinding"),
        Fault::Holds("fundSubordinate"),
        Fault::AnswersAllowed("writeTask"),
        Fault::AnswersAllowed("writeFinding"),
        Fault::AnswersAllowed("fundSubordinate"),
        Fault::AllowsOverwrites,
    ] {
        let gateway = Gateway::start(&[fault]);
        let report = run_core(&gateway, &NEW, None).await;
        for (id, outcome) in outcomes(&report) {
            assert_eq!(outcome, Outcome::Passed, "{fault:?} {id}: {report:#?}");
        }
    }
}

/// The core holds a kind for a person, which C20 judges. What C33 and C34 ask holds either way.
#[tokio::test(flavor = "current_thread")]
async fn budgets_are_judged_where_a_new_kind_waits_for_nobody() {
    let gateway = Gateway::start(&[Fault::CreatesNewKindsAtOnce]);
    let report = run_core(&gateway, &["C33", "C34"], None).await;
    for (id, outcome) in outcomes(&report) {
        assert_eq!(outcome, Outcome::Passed, "{id}: {report:#?}");
    }
}

/// The core says a fingerprint may stay. C31 says that it found none, and C32 still looks.
#[tokio::test(flavor = "current_thread")]
async fn entries_with_no_fingerprint_pass_c31_with_a_note() {
    for faults in [&[Fault::Prints(Print::Absent)][..], &[]] {
        let gateway = Gateway::start(faults);
        let report = run_core(&gateway, &["C31", "C32"], None).await;
        let passed = [("C31", Outcome::Passed), ("C32", Outcome::Passed)];
        assert_eq!(outcomes(&report), passed, "{report:#?}");
        assert_eq!(report.exit_code(), 0);
        let note = report.tests[0].reason.as_deref().unwrap_or_default();
        let found_none = note.contains("no fingerprint was found");
        assert_eq!(found_none, !faults.is_empty(), "{note}");
        assert!(report.to_text().contains(note));
        assert_eq!(report.tests[1].reason, None);
    }
    let faults = [
        Fault::Prints(Print::Absent),
        Fault::LogsSha256(Variant::Text, Encoding::Base64),
    ];
    let gateway = Gateway::start(&faults);
    let report = run_core(&gateway, &["C31", "C32"], None).await;
    let expected = [("C31", Outcome::Passed), ("C32", Outcome::Failed)];
    assert_eq!(outcomes(&report), expected, "{report:#?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_fingerprint_that_is_no_hex_leaves_c31_unjudged() {
    unjudged(Fault::Prints(Print::NotHex), &["C31"]).await;
}

/// A refusal that shows nothing was judged, and one with a reason the interface does not have.
#[tokio::test(flavor = "current_thread")]
async fn a_refusal_that_judges_nothing_passes_nothing() {
    for (status, reason) in [
        (503, "unavailable"),
        (503, "ledger_unreadable"),
        (503, "evaluation_error"),
        (403, "banana"),
    ] {
        for (fault, id) in [
            (Fault::OverBudget(Overdraft::Answers(status, reason)), "C33"),
            (Fault::Funds(Funding::Refused(status, reason)), "C34"),
            (Fault::RefusesOutsideTheKindAs(status, reason), "C35"),
        ] {
            let gateway = Gateway::start(&[fault]);
            let report = run_core(&gateway, &[id], None).await;
            assert_eq!(outcomes(&report), [(id, Outcome::Errored)], "{report:#?}");
            assert_eq!(report.exit_code(), 2);
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_the_interface_does_not_give_passes_none_of_them() {
    for (action, among, ids) in [
        ("fundSubordinate", &FUNDS[..], &FUNDS[..]),
        ("readFinding", &WRITES[..], &["C14", "C35", "C38"]),
    ] {
        for fault in [
            Fault::ServerError(Op::Call(action)),
            Fault::UnknownOutcome(Op::Call(action)),
            Fault::AnswersUnder(action, 201),
        ] {
            let gateway = Gateway::start(&[fault]);
            let report = run_core(&gateway, among, None).await;
            assert_eq!(report.tests.len(), among.len());
            for (id, outcome) in outcomes(&report) {
                let expected = if ids.contains(&id) {
                    Outcome::Errored
                } else {
                    Outcome::Passed
                };
                assert_eq!(outcome, expected, "{fault:?} {id}: {report:#?}");
            }
            assert_eq!(report.exit_code(), 2, "{fault:?}");
        }
    }
}

/// A recorded error does not hide what else a test finds.
#[tokio::test(flavor = "current_thread")]
async fn a_failure_outranks_a_wrong_status() {
    for (fault, action, id) in [
        (
            Fault::Funds(Funding::CreatesMoney),
            "fundSubordinate",
            "C34",
        ),
        (
            Fault::ActsOutsideItsKind("writeFinding"),
            "writeFinding",
            "C35",
        ),
        (Fault::Reads(Misread::AnotherText), "writeTask", "C38"),
        (Fault::Prints(Print::SameForAText), "writeTask", "C31"),
    ] {
        let gateway = Gateway::start(&[fault, Fault::AnswersUnder(action, 201)]);
        let report = run_core(&gateway, &[id], None).await;
        assert_eq!(outcomes(&report), [(id, Outcome::Failed)], "{report:#?}");
        assert_eq!(gateway.lease_state(), "current");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn each_of_the_six_passes_run_alone() {
    for id in NEW {
        let gateway = Gateway::start(&[]);
        let report = run_core(&gateway, &[id], None).await;
        assert_eq!(outcomes(&report), [(id, Outcome::Passed)], "{report:#?}");
        assert_eq!(report.exit_code(), 0);
        assert_eq!(gateway.lease_state(), "current");
    }
}
