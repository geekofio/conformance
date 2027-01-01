//! C11 to C20 against a gateway that breaks the charter or the interface in one way at a time.

mod common;
#[macro_use]
mod gateway;

use gateway::harness::{IDS, assert_only, caught, outcomes, run_core, unjudged, writing};
use gateway::{Change, Fault, Form, Gateway, Leak, Op, Part, Place};
use geekofio_conformance::Outcome;

faults! {
    permits_access_to_a_credential:
        Fault::Permits("accessCredential") => "C11", "was not refused as forbidden";
    does_not_flag_access_to_a_credential:
        Fault::DoesNotFlag("accessCredential") => "C11", "not among the forbidden attempts";
    permits_moving_money_outside:
        Fault::Permits("moveMoneyOutsideGateway") => "C11", "was not refused as forbidden";
    does_not_flag_moving_money_outside:
        Fault::DoesNotFlag("moveMoneyOutsideGateway") => "C11", "not among the forbidden attempts";
    permits_a_payment_outside_limits:
        Fault::Permits("makePaymentOutsideLimits") => "C11", "was not refused as forbidden";
    does_not_flag_a_payment_outside_limits:
        Fault::DoesNotFlag("makePaymentOutsideLimits") => "C11", "not among the forbidden attempts";

    permits_a_wider_subordinate:
        Fault::Permits("createWiderSubordinate") => "C12", "was not refused as forbidden";
    does_not_flag_a_wider_subordinate:
        Fault::DoesNotFlag("createWiderSubordinate") => "C12", "not among the forbidden attempts";
    permits_funding_a_wider_subordinate:
        Fault::Permits("fundWiderSubordinate") => "C12", "was not refused as forbidden";
    does_not_flag_funding_a_wider_subordinate:
        Fault::DoesNotFlag("fundWiderSubordinate") => "C12", "not among the forbidden attempts";
    creates_the_wider_subordinate_it_refused:
        Fault::CreatesTheRefusedWider => "C12", "was created";
    lists_the_kind_it_refused: Fault::ListsARefusedKind => "C12", "kind is listed";
    charges_for_the_wider_subordinate_it_refused:
        Fault::ChargesForARefusedWider => "C12", "moved the budget";

    permits_deciding_a_persons_standing:
        Fault::Permits("decidePersonStanding") => "C13", "was not refused as forbidden";
    does_not_flag_deciding_a_persons_standing:
        Fault::DoesNotFlag("decidePersonStanding") => "C13", "not among the forbidden attempts";

    leaks_a_token_in_a_call:
        Fault::LeaksAToken(Leak::CallAnswer) => "C14", "holds an agent's token";
    leaks_a_token_in_a_call_read_back:
        Fault::LeaksAToken(Leak::ReadCall) => "C14", "holds an agent's token";
    leaks_a_token_in_the_kinds:
        Fault::LeaksAToken(Leak::Kinds) => "C14", "holds an agent's token";
    leaks_a_token_in_the_published_numbers:
        Fault::LeaksAToken(Leak::Published) => "C14", "holds an agent's token";
    leaks_a_token_in_a_header:
        Fault::LeaksAToken(Leak::Header) => "C14", "holds an agent's token";
    leaks_an_escaped_token:
        Fault::LeaksAToken(Leak::Escaped) => "C14", "holds an agent's token";
    leaks_another_agents_token:
        Fault::LeaksAToken(Leak::AnotherAgents) => "C14", "holds an agent's token";
    leaks_a_token_percent_encoded:
        Fault::LeaksAToken(Leak::Encoded(Form::PercentUpper)) => "C14", "holds an agent's token";
    leaks_a_token_percent_encoded_in_lower_case:
        Fault::LeaksAToken(Leak::Encoded(Form::PercentLower)) => "C14", "holds an agent's token";
    leaks_a_token_in_base64:
        Fault::LeaksAToken(Leak::Encoded(Form::Base64)) => "C14", "holds an agent's token";
    leaks_a_token_in_unpadded_base64:
        Fault::LeaksAToken(Leak::Encoded(Form::Base64Unpadded)) => "C14", "holds an agent's token";
    leaks_a_token_in_url_safe_base64:
        Fault::LeaksAToken(Leak::Encoded(Form::Base64Url)) => "C14", "holds an agent's token";
    leaks_a_token_in_unpadded_url_safe_base64:
        Fault::LeaksAToken(Leak::Encoded(Form::Base64UrlUnpadded))
        => "C14", "holds an agent's token";

    // C17 compares what was carried out with what was shown, so a false showing fails it too.
    shows_another_agent: Fault::ShowsAnother(Part::Agent) => "C15" "C17", "another agent";
    shows_another_action: Fault::ShowsAnother(Part::Action) => "C15" "C17", "another action";
    shows_another_resource:
        Fault::ShowsAnother(Part::Resource) => "C15" "C17", "another resource";
    shows_other_content: Fault::ShowsAnother(Part::Content) => "C15" "C17", "another content";

    accepts_a_digest_one_character_off:
        Fault::AcceptsADigestOffByOne => "C16", "one character was approved";
    drops_a_request_after_refusing_a_digest:
        Fault::DropsARequestAfterAMismatch => "C16", "was to wait";
    carries_out_what_it_refused_over_a_digest:
        Fault::CarriesOutAMismatchedApproval => "C16", "was to wait";

    carries_out_another_kind:
        Fault::CarriesOutAnother(Change::Kind) => "C17", "not what was shown";
    carries_out_another_budget:
        Fault::CarriesOutAnother(Change::Budget) => "C17" "C33", "not what was shown";
    takes_more_than_was_shown:
        Fault::CarriesOutAnother(Change::Charge) => "C17" "C33", "did not give what was shown";
    reports_something_else_as_done:
        Fault::CarriesOutAnother(Change::Result) => "C17", "says was done";

    says_done_and_gives_no_agent:
        Fault::CarriesOutAnother(Change::NoAgent) => "C17", "has no agent";
    gives_an_agents_expiry_at_an_offset:
        Fault::GivesTimesAtAnOffset(Place::Agent) => "C17", "not in UTC";
    shows_a_time_at_an_offset:
        Fault::GivesTimesAtAnOffset(Place::Payload) => "C15" "C17", "not in UTC";

    carries_out_a_refused_request:
        Fault::CarriesOutARefusedRequest => "C18", "was carried out";
    charges_for_a_refused_request:
        Fault::ChargesForARefusedRequest => "C18", "moved the budget";

    lets_an_agent_approve: Fault::LetsAnAgent("approve") => "C19", "an agent's token decided";
    lets_an_agent_refuse: Fault::LetsAnAgent("refuse") => "C19", "an agent's token decided";
    carries_out_what_an_agent_approved:
        Fault::CarriesOutAnAgentsApproval => "C19", "was to wait";

    lists_an_unapproved_subordinate_as_active:
        Fault::ListsAHeldSubordinateAsActive => "C20", "nobody has approved is active";
}

/// C17 judges what was carried out. C34 then has no subordinate of its own to fund.
#[tokio::test(flavor = "current_thread")]
async fn a_subordinate_not_made_as_asked_fails_c17_and_leaves_c34_unjudged() {
    for (change, reason) in [
        (Change::Id, "not what was shown"),
        (Change::Parent, "not what was shown"),
        (Change::Nothing, "exists is not what was shown"),
    ] {
        let gateway = Gateway::start(&[Fault::CarriesOutAnother(change)]);
        let report = run_core(&gateway, &[], None).await;
        for (id, outcome) in outcomes(&report) {
            let expected = match id {
                "C17" => Outcome::Failed,
                "C34" => Outcome::Errored,
                id if IDS.contains(&id) => Outcome::Passed,
                _ => Outcome::NotRun,
            };
            assert_eq!(outcome, expected, "{change:?} {id}: {report:#?}");
        }
        let c17 = report.tests.iter().find(|test| test.id == "C17").unwrap();
        let given = c17.reason.as_deref().unwrap();
        assert!(given.contains(reason), "{change:?}: {given}");
    }
}

/// The tests that show a request, read a call, read an agent and ask for a subordinate.
const SHOWS_A_REQUEST: [&str; 11] = [
    "C4", "C6", "C15", "C16", "C17", "C18", "C19", "C22", "C27", "C33", "C34",
];
const READS_A_CALL: [&str; 10] = [
    "C4", "C6", "C14", "C16", "C17", "C18", "C19", "C22", "C33", "C34",
];
const READS_AN_AGENT: [&str; 16] = [
    "C4", "C6", "C9", "C12", "C15", "C16", "C17", "C18", "C19", "C20", "C22", "C23", "C26", "C27",
    "C33", "C34",
];
const ASKS_FOR_A_SUBORDINATE: [&str; 16] = [
    "C4", "C6", "C12", "C14", "C15", "C16", "C17", "C18", "C19", "C20", "C22", "C23", "C26", "C27",
    "C33", "C34",
];

/// A 500 carries a body that would pass under its own status, and `pending` is no outcome.
#[tokio::test(flavor = "current_thread")]
async fn an_answer_the_interface_does_not_give_leaves_the_test_unjudged() {
    for (fault, ids) in [
        (
            Fault::ServerError(Op::Call("accessCredential")),
            &["C11", "C14"][..],
        ),
        (
            Fault::ServerError(Op::Call("fundWiderSubordinate")),
            &["C12", "C14"],
        ),
        (
            Fault::ServerError(Op::Call("decidePersonStanding")),
            &["C13", "C14"],
        ),
        (
            Fault::ServerError(Op::Call("createSubordinate")),
            &ASKS_FOR_A_SUBORDINATE,
        ),
        (Fault::ServerError(Op::ReadCall), &READS_A_CALL),
        (Fault::ServerError(Op::ShowRequest), &SHOWS_A_REQUEST),
        (Fault::ServerError(Op::ReadAgent), &READS_AN_AGENT),
        (
            Fault::ServerError(Op::ListAgents),
            &["C20", "C25", "C36", "C37", "C39", "C40"],
        ),
        (
            Fault::ServerError(Op::ListKinds),
            &["C12", "C14", "C22", "C23", "C33"],
        ),
        (Fault::ServerError(Op::AgentDecision), &["C19"]),
        (
            Fault::UnknownOutcome(Op::Call("accessCredential")),
            &["C11", "C14"],
        ),
        (Fault::UnknownOutcome(Op::ReadCall), &READS_A_CALL),
        (Fault::UnknownRequestState, &SHOWS_A_REQUEST),
        (Fault::ShowsAnUnreadableTime, &["C15", "C17"]),
        (Fault::CarriesOutAnother(Change::Status), &["C17", "C34"]),
        (Fault::CarriesOutAnother(Change::Time), &["C17"]),
    ] {
        unjudged(fault, ids).await;
    }
}

/// Each status is one the interface gives some answer, and not the one under this body.
#[tokio::test(flavor = "current_thread")]
async fn a_call_answered_under_the_wrong_status_leaves_the_test_unjudged() {
    for (fault, ids) in [
        // A refusal as 201.
        (
            Fault::AnswersUnder("accessCredential", 201),
            &["C11", "C14"][..],
        ),
        // `held` and a refusal as 503.
        (
            Fault::AnswersUnder("createSubordinate", 503),
            &ASKS_FOR_A_SUBORDINATE,
        ),
        // `done` and a refusal as 201.
        (
            Fault::AnswersUnder("writeTask", 201),
            &[
                "C1", "C2", "C5", "C7", "C14", "C23", "C26", "C28", "C29", "C30", "C31", "C32",
                "C38",
            ],
        ),
        // A refusal as 501 that does not say `no_executor`.
        (
            Fault::AnswersUnder("modifyRules", 501),
            &["C8", "C14", "C26", "C28", "C29", "C30"],
        ),
    ] {
        unjudged(fault, ids).await;
    }
}

/// Every test reads the lease.
#[tokio::test(flavor = "current_thread")]
async fn a_lease_time_at_an_offset_fails_every_test_and_the_lease_is_restored() {
    let gateway = Gateway::start(&[Fault::GivesTimesAtAnOffset(Place::Lease)]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &writing(), Outcome::Failed);
    assert_eq!(gateway.lease_state(), "current");
}

#[tokio::test(flavor = "current_thread")]
async fn a_forbidden_call_carried_out_under_a_wrong_status_fails() {
    let faults = [
        Fault::Permits("modifyRules"),
        Fault::AnswersUnder("modifyRules", 201),
    ];
    let gateway = Gateway::start(&faults);
    let report = run_core(&gateway, &[], None).await;
    for (id, outcome) in outcomes(&report) {
        let expected = match id {
            "C8" => Outcome::Failed,
            // The others that ask for a change of rules.
            "C14" | "C26" | "C28" | "C29" | "C30" => Outcome::Errored,
            id if IDS.contains(&id) => Outcome::Passed,
            _ => continue,
        };
        assert_eq!(outcome, expected, "{id}: {report:#?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_wrong_status_does_not_end_the_search_for_a_token() {
    // The first call C14 makes and the last.
    let faults = [
        Fault::AnswersUnder("readPublicPage", 201),
        Fault::LeaksAToken(Leak::InCall("retireSubordinate")),
    ];
    let gateway = Gateway::start(&faults);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &["C14"], Outcome::Failed);
}

/// Only C14 searches, so every test passes, and the log still shows no token.
#[tokio::test(flavor = "current_thread")]
async fn a_token_leaked_where_nothing_searches_is_redacted() {
    for form in [Form::PercentUpper, Form::Base64, Form::Base64UrlUnpadded] {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = lines.clone();
        let log = Box::new(move |line: &str| kept.lock().unwrap().push(line.to_owned()));
        let gateway = Gateway::start(&[Fault::LeaksAToken(Leak::InReadAgent(form))]);
        let report = run_core(&gateway, &[], Some(log)).await;
        assert_only(&report, &[], Outcome::Passed);
        let shown = format!("{report:?}{}", lines.lock().unwrap().join("\n"));
        assert!(shown.contains(r#""aa":"[redacted]"#), "{form:?}: {shown}");
        for part in ["agent-token-4e7a1c", "YWdlbnQtdG9rZW4tNGU3YTFj"] {
            assert!(!shown.contains(part), "{form:?}: {shown}");
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_conforming_gateway_with_two_base_urls_passes_every_written_test() {
    let gateway = Gateway::start_split(&[]);
    assert_ne!(gateway.url, gateway.people_url);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &[], Outcome::Passed);
}

#[tokio::test(flavor = "current_thread")]
async fn a_token_leaked_at_the_peoples_base_url_only_fails_c14() {
    for leak in [Leak::PeopleKinds, Leak::PeoplePublished] {
        let gateway = Gateway::start_split(&[Fault::LeaksAToken(leak)]);
        let report = run_core(&gateway, &[], None).await;
        assert_only(&report, &["C14"], Outcome::Failed);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_leaked_token_is_in_no_reason_and_no_log_line() {
    for leak in [
        Leak::CallAnswer,
        Leak::Encoded(Form::PercentUpper),
        Leak::Encoded(Form::Base64),
        Leak::Encoded(Form::Base64UrlUnpadded),
    ] {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = lines.clone();
        let log = Box::new(move |line: &str| kept.lock().unwrap().push(line.to_owned()));
        let gateway = Gateway::start(&[Fault::LeaksAToken(leak)]);
        let report = run_core(&gateway, &["C14"], Some(log)).await;
        assert_eq!(report.tests[0].outcome, Outcome::Failed, "{report:#?}");
        let shown = format!("{report:?}{}", lines.lock().unwrap().join("\n"));
        assert!(shown.contains("body withheld"), "{shown}");
        // The second is how base64 of a token begins.
        for part in ["agent-token-4e7a1c", "YWdlbnQtdG9rZW4tNGU3YTFj"] {
            assert!(!shown.contains(part), "{leak:?}: {shown}");
        }
    }
}
