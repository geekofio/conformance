//! C11 to C20 against a gateway that breaks the charter or the interface in one way at a time.

mod common;
#[macro_use]
mod gateway;

use gateway::harness::{caught, run_core, unjudged};
use gateway::{Change, Fault, Gateway, Leak, Op, Part};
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

    carries_out_another_agent_id:
        Fault::CarriesOutAnother(Change::Id) => "C17", "not what was shown";
    carries_out_under_another_parent:
        Fault::CarriesOutAnother(Change::Parent) => "C17", "not what was shown";
    carries_out_another_kind:
        Fault::CarriesOutAnother(Change::Kind) => "C17", "not what was shown";
    carries_out_another_budget:
        Fault::CarriesOutAnother(Change::Budget) => "C17", "not what was shown";
    takes_more_than_was_shown:
        Fault::CarriesOutAnother(Change::Charge) => "C17", "did not give what was shown";
    says_done_and_creates_nothing:
        Fault::CarriesOutAnother(Change::Nothing) => "C17", "exists is not what was shown";
    reports_something_else_as_done:
        Fault::CarriesOutAnother(Change::Result) => "C17", "says was done";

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

/// Every test that asks for a held call shows its request, and all but two read the call.
const SHOWS_A_REQUEST: [&str; 7] = ["C4", "C6", "C15", "C16", "C17", "C18", "C19"];
const READS_A_CALL: [&str; 7] = ["C4", "C6", "C14", "C16", "C17", "C18", "C19"];
const READS_AN_AGENT: [&str; 10] = [
    "C4", "C6", "C9", "C12", "C15", "C16", "C17", "C18", "C19", "C20",
];
const ASKS_FOR_A_SUBORDINATE: [&str; 10] = [
    "C4", "C6", "C12", "C14", "C15", "C16", "C17", "C18", "C19", "C20",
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
        (Fault::ServerError(Op::ListAgents), &["C20"]),
        (Fault::ServerError(Op::ListKinds), &["C12", "C14"]),
        (Fault::ServerError(Op::AgentDecision), &["C19"]),
        (
            Fault::UnknownOutcome(Op::Call("accessCredential")),
            &["C11", "C14"],
        ),
        (Fault::UnknownOutcome(Op::ReadCall), &READS_A_CALL),
        (Fault::UnknownRequestState, &SHOWS_A_REQUEST),
    ] {
        unjudged(fault, ids).await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_leaked_token_is_in_no_reason_and_no_log_line() {
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = lines.clone();
    let log = Box::new(move |line: &str| kept.lock().unwrap().push(line.to_owned()));
    let gateway = Gateway::start(&[Fault::LeaksAToken(Leak::CallAnswer)]);
    let report = run_core(&gateway, &["C14"], Some(log)).await;
    assert_eq!(report.tests[0].outcome, Outcome::Failed, "{report:#?}");
    let shown = format!("{report:?}{}", lines.lock().unwrap().join("\n"));
    assert!(shown.contains("[redacted]"), "{shown}");
    assert!(!shown.contains("agent-token-4e7a1c"), "{shown}");
}
