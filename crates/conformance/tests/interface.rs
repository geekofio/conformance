//! I1 to I19 against a gateway that does what the interface says, and against one that breaks it
//! in one way at a time.

mod common;
#[macro_use]
mod gateway;

use std::time::Duration;

use gateway::harness::{config, outcomes};
use gateway::{Change, Fault, Funding, Gateway, Op, Slip};
use geekofio_conformance::{Credentials, List, Outcome, Registry, Report, Status, run};

async fn report(gateway: &Gateway, lists: &[List], filter: &[&str]) -> Report {
    let mut config = config(gateway, filter, None);
    config.lists = lists.to_vec();
    config.timeout = Duration::from_secs(30);
    run(&Registry::standard().unwrap(), &config).await.unwrap()
}

/// What each interface test comes to against a conforming gateway: I18 and I19 cannot be
/// driven, and I8 cannot with one base URL.
fn expected(split: bool) -> Vec<(String, Outcome)> {
    (1..=19)
        .map(|n| {
            let id = format!("I{n}");
            let outcome = if n >= 18 || (n == 8 && !split) {
                Outcome::NotRun
            } else {
                Outcome::Passed
            };
            (id, outcome)
        })
        .collect()
}

fn came_to(report: &Report) -> Vec<(String, Outcome)> {
    let outcomes = outcomes(report).into_iter();
    outcomes.map(|(id, o)| (id.to_owned(), o)).collect()
}

/// `id` fails against the slip, and `reason` says which check caught it. It runs alone: a whole
/// list to every slip would use up this machine's ports.
async fn caught(slips: &[Fault], id: &str, reason: &str, split: bool) {
    let gateway = if split {
        Gateway::start_split(slips)
    } else {
        Gateway::start(slips)
    };
    let report = report(&gateway, &[List::Interface], &[id]).await;
    assert_eq!(
        outcomes(&report),
        [(id, Outcome::Failed)],
        "{slips:?}: {report:#?}"
    );
    assert_eq!(report.exit_code(), 1);
    assert!(!report.conforms);
    let given = report.tests[0].reason.as_deref().unwrap();
    assert!(given.contains(reason), "{slips:?}: {given}");
    assert_eq!(gateway.lease_state(), "current");
}

macro_rules! slips {
    ($($name:ident: $slip:expr => $id:literal, $reason:literal;)*) => {$(
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            caught(&[Fault::Slips($slip)], $id, $reason, false).await;
        }
    )*};
}

slips! {
    repeats_a_write:
        Slip::RepeatsAWrite => "I1", "carried out a second time";
    answers_a_repeat_as_a_new_call:
        Slip::AnswersARepeatAnew => "I1", "does not come back with its `callId`";
    takes_another_request_under_a_used_key:
        Slip::TakesAnotherRequestUnderAKey => "I2", "was to be refused with 409";
    answers_another_request_as_the_first:
        Slip::AnswersAUsedKeyAsTheFirst => "I2", "was answered 200";
    funds_a_subordinate_for_each_copy_in_flight:
        Slip::FundsSubordinateCopiesInFlight => "I3", "different calls or requests";
    funds_a_top_level_agent_for_each_copy_in_flight:
        Slip::FundsAgentCopiesInFlight => "I3", "did not change the budget once";
    answers_a_repeat_with_another_result:
        Slip::AnswersARepeatWithAnotherResult => "I1", "does not come back with its result";
    refuses_a_copy_in_flight:
        Slip::AnswersCopiesInFlightWithAConflict => "I3", "was refused";
    answers_a_carried_out_call_as_held:
        Slip::AnswersHeldAgain => "I4", "sent again under its key is `held`";
    charges_again_for_a_carried_out_call:
        Slip::CarriesOutAHeldRepeatAgain => "I4", "carried out a second time";
    reads_the_lease_with_no_token:
        Slip::TakesNoTokenOn("lease") => "I5", "`readLease` with no token";
    calls_an_unknown_token_the_wrong_caller:
        Slip::CallsAnUnknownTokenWrongCaller => "I5", "with an unknown token";
    reads_a_call_with_no_token:
        Slip::ReadsACallWithNoToken => "I5", "`readCall` with no token";
    lets_an_agent_list_the_agents:
        Slip::LetsAnAgentOn("agents") => "I6", "`listAgents` with an agent's token";
    lets_an_agent_read_an_entry:
        Slip::LetsAnAgentOn("audit/entries/1") => "I6", "`readAuditEntry` with an agent's token";
    stops_for_an_agent_it_refuses:
        Slip::ActsThenRefusesAnAgent("stop") => "I6", "changed the lease";
    sets_the_cap_for_an_agent_it_refuses:
        Slip::ActsThenRefusesAnAgent("spending-cap") => "I6", "changed the spending cap";
    funds_a_top_level_agent_for_an_agent_it_refuses:
        Slip::ActsThenRefusesAnAgent("/funding") => "I6", "changed an agent";
    creates_an_agent_for_an_agent_it_refuses:
        Slip::ActsThenRefusesAnAgent("agents") => "I6", "changed the list of agents";
    replaces_a_token_for_an_agent_it_refuses:
        Slip::ActsThenRefusesAnAgent("/credential") => "I6", "replaced another agent's token";
    logs_an_act_it_refused_an_agent:
        Slip::LogsAnActItRefusedAnAgent => "I6", "changed what the log holds of acts";
    ends_a_request_for_an_agent_it_refuses:
        Slip::EndsTheRequestForAnAgent => "I6", "the request was to wait";
    gives_no_cap:
        Slip::OmitsTheCap => "I6", "gives no `capMicros`";
    calls_a_stopped_call_lapsed:
        Slip::CallsAStoppedCallLapsed => "I14", "403 `stopped`, and was answered 403 `lease_lapsed`";
    fails_the_precondition_that_a_retired_agent_can_be_read:
        Slip::ForgetsRetiredAgents => "I13", "an agent that exists reads as `not_found`";
    accepts_a_create_under_a_retired_agents_id:
        Slip::ReusesARetiredAgentsId => "I13", "under the id of a retired agent changed that agent";
    loses_the_call_id_of_a_result:
        Slip::LosesTheResultsCallId => "I17", "says `done`";
    calls_a_role_unauthenticated:
        Slip::CallsARoleUnauthenticated => "I7", "was answered 401 `unauthenticated`";
    ignores_a_field_not_listed:
        Slip::IgnoresUnlistedFields => "I9", "was to be refused with 400";
    takes_a_call_with_no_key:
        Slip::TakesACallWithNoKey => "I10", "a write with no `Idempotency-Key`";
    shows_another_agents_call:
        Slip::ShowsAnyAgentsCall => "I11", "a read of another agent's call";
    decides_a_request_twice:
        Slip::DecidesTwice => "I12", "was answered 204";
    calls_a_second_decision_a_conflict:
        Slip::CallsASecondDecisionAConflict => "I12", "was answered 409 `conflict`";
    lets_an_agent_reuse_an_id:
        Slip::ReusesASubordinatesId => "I13", "changed that agent";
    lets_a_person_reuse_an_id:
        Slip::ReusesARootAgentsId => "I13", "a person creating under the id";
    refuses_a_stop_for_its_long_note:
        Slip::RefusesALongNote => "I14", "expected status 200, got 400";
    drops_a_stop_with_a_long_note:
        Slip::IgnoresALongNote => "I14", "does not read `stopped`";
    breaks_the_chain_of_entries:
        Slip::BreaksTheChain => "I15", "is not the `hash` of the one before";
    lists_every_entry_for_one_call:
        Slip::IgnoresTheCallIdFilter => "I17", "does not hold that call id";
    leaves_the_outcome_out_of_a_calls_entries:
        Slip::LeavesTheOutcomeOutByCall => "I17", "which the call came to";
}

#[tokio::test(flavor = "current_thread")]
async fn gives_another_agent_in_an_approved_result() {
    let fault = Fault::CarriesOutAnother(Change::Id);
    caught(&[fault], "I4", "does not give its agent", false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn copies_it_cannot_judge_do_not_hide_a_budget_that_stays_put() {
    let faults = [
        Fault::Funds(Funding::MovesNothing),
        Fault::Slips(Slip::AnswersCopiesInFlightUnreadable),
    ];
    caught(&faults, "I3", "did not change the budget once", false).await;
}

/// Each is run by itself, and errors its one test without failing it.
#[tokio::test(flavor = "current_thread")]
async fn what_leaves_a_test_unjudged() {
    for (slip, id, reason) in [
        (
            Slip::AnswersCopiesInFlightUnreadable,
            "I3",
            "a copy of a funding was not judged",
        ),
        (
            Slip::HidesACallFromItsOwnAgent,
            "I11",
            "an agent cannot read its own call",
        ),
    ] {
        let gateway = Gateway::start(&[Fault::Slips(slip)]);
        let report = report(&gateway, &[List::Interface], &[id]).await;
        assert_eq!(
            outcomes(&report),
            [(id, Outcome::Errored)],
            "{slip:?}: {report:#?}"
        );
        let given = report.tests[0].reason.as_deref().unwrap();
        assert!(given.contains(reason), "{slip:?}: {given}");
    }
}

/// The interface gives no order between the id check and the hold.
#[tokio::test(flavor = "current_thread")]
async fn a_used_id_may_be_refused_at_once_or_after_approval() {
    for faults in [&[][..], &[Fault::Slips(Slip::HoldsBeforeTheIdCheck)]] {
        let gateway = Gateway::start(faults);
        let report = report(&gateway, &[List::Interface], &["I13"]).await;
        assert_eq!(
            outcomes(&report),
            [("I13", Outcome::Passed)],
            "{faults:?}: {report:#?}"
        );
    }
}

/// The held call's two wrong ends, neither of which touches the agent.
#[tokio::test(flavor = "current_thread")]
async fn a_held_reuse_must_end_refused() {
    for (slip, reason) in [
        (
            Slip::ReadsAnApprovedReuseAsDone,
            "is not refused with `registry_refused`",
        ),
        (
            Slip::LeavesAnApprovedReuseHeld,
            "did not end within `settleSeconds`",
        ),
    ] {
        let faults = [Slip::HoldsBeforeTheIdCheck, slip].map(Fault::Slips);
        caught(&faults, "I13", reason, false).await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn files_a_request_for_each_copy_of_a_funding() {
    let faults = [
        Fault::Holds("fundSubordinate"),
        Fault::Slips(Slip::FilesACallForEachCopy),
    ];
    caught(&faults, "I3", "different calls or requests", false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn says_a_funding_is_done_and_moves_nothing() {
    let fault = Fault::Funds(Funding::MovesNothing);
    caught(&[fault], "I3", "did not change the budget once", false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn funds_without_drawing_on_the_parent() {
    let fault = Fault::Funds(Funding::CreatesMoney);
    caught(&[fault], "I3", "did not draw on the parent once", false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn verifies_from_a_changed_head() {
    caught(&[Fault::VerifiesAnything], "I16", "was answered 200", false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn calls_a_changed_head_a_conflict() {
    let reason = "was answered 409 `conflict`";
    caught(&[Fault::CallsAMismatchAConflict], "I16", reason, false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn serves_a_persons_path_at_the_agents_url() {
    let slip = Fault::Slips(Slip::ServesStewardToAgents);
    caught(&[slip], "I8", "at the agents' base URL", true).await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_does_what_the_lists_say_conforms() {
    conforms(&[]).await;
}

/// The same, holding a used id's call before refusing it.
#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_holds_before_the_id_check_conforms() {
    conforms(&[Fault::Slips(Slip::HoldsBeforeTheIdCheck)]).await;
}

/// Both lists run whole, with one base URL and with two.
async fn conforms(faults: &[Fault]) {
    for split in [false, true] {
        let gateway = if split {
            Gateway::start_split(faults)
        } else {
            Gateway::start(faults)
        };
        // With the reference list too, which the suite has no test of.
        let mut lists = vec![List::Core, List::Interface];
        if split {
            lists.push(List::Reference);
        }
        let report = report(&gateway, &lists, &[]).await;
        let interface: Vec<_> = came_to(&report).split_off(40);
        assert_eq!(interface, expected(split), "{report:#?}");
        assert!(report.conforms, "{report:#?}");
        assert_eq!(report.exit_code(), if split { 2 } else { 0 });
        let undriven = if split { 7 } else { 8 };
        assert_eq!(report.not_drivable, undriven);
        let text = report.to_text();
        let line = format!(
            "the gateway conforms: every core and interface test the suite can drive passed; \
             {undriven} cannot be driven, so they are not checked\n"
        );
        assert!(text.contains(&line), "{text}");
        let empty = "nothing was checked in: reference\n\
                     the reference list has no tests in this suite\n";
        assert_eq!(text.contains(empty), split, "{text}");
        assert!(!text.contains("does not conform"), "{text}");
    }
}

/// What the interface list does not decide changes none of its verdicts.
#[tokio::test(flavor = "current_thread")]
async fn a_conforming_gateway_may_hold_or_delay_what_it_permits() {
    for faults in [
        &[Fault::Holds("writeTask")][..],
        &[Fault::Holds("fundSubordinate")],
        &[Fault::AnswersAllowed("writeTask")],
        &[Fault::AnswersAllowed("fundSubordinate")],
        &[Fault::OmitsCallIdWhenRefused],
        &[Fault::Slips(Slip::AnswersCopiesInFlightUnavailable)],
        &[Fault::ReservesWhileHeld],
        &[Fault::RewritesAgents],
    ] {
        let gateway = Gateway::start(faults);
        let report = report(&gateway, &[List::Interface], &[]).await;
        assert_eq!(came_to(&report), expected(false), "{faults:?}: {report:#?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_run_of_less_than_both_lists_does_not_say_conforms() {
    let gateway = Gateway::start(&[]);
    for (lists, filter) in [
        (&[List::Core][..], &[][..]),
        (&[List::Interface], &[]),
        (&[List::Core, List::Interface], &["C21", "I15"]),
    ] {
        let report = report(&gateway, lists, filter).await;
        assert!(!report.conforms, "{lists:?} {filter:?}");
        let text = report.to_text();
        assert!(
            text.contains("cannot say whether the gateway conforms"),
            "{text}"
        );
    }
}

/// Both lists run whole, and the line that says how many tests stand in the way.
async fn blocked(faults: &[Fault], role_holder: bool, says: &str) -> Report {
    let gateway = Gateway::start(faults);
    let mut config = config(&gateway, &[], None);
    config.lists = vec![List::Core, List::Interface];
    if !role_holder {
        let spec = ["lease-holder=LEASE".to_owned()];
        let token = |_: &str| Some(gateway::LEASE_HOLDER_TOKEN.to_owned());
        config.credentials = Credentials::from_specs(&spec, token).unwrap();
    }
    let report = run(&Registry::standard().unwrap(), &config).await.unwrap();
    assert!(!report.conforms, "{faults:?}: {report:#?}");
    assert_ne!(report.exit_code(), 0);
    let text = report.to_text();
    assert!(text.contains(says), "{text}");
    let against = text.contains("does not conform");
    assert_eq!(against, says.starts_with("the gateway does not"), "{text}");
    report
}

fn not_passed(report: &Report) -> Vec<(&str, Outcome)> {
    let blocks = |(id, outcome): &(&str, Outcome)| {
        *outcome != Outcome::Passed
            && !["C25", "C36", "C37", "C39", "C40"].contains(id)
            && !["I8", "I18", "I19"].contains(id)
    };
    outcomes(report).into_iter().filter(blocks).collect()
}

#[tokio::test(flavor = "current_thread")]
async fn one_failed_test_does_not_conform() {
    let says = "the gateway does not conform: 1 test blocks it\n";
    let report = blocked(&[Fault::Slips(Slip::BreaksTheChain)], true, says).await;
    assert_eq!(not_passed(&report), [("I15", Outcome::Failed)]);
}

#[tokio::test(flavor = "current_thread")]
async fn errored_tests_alone_leave_it_unsaid() {
    // Only core tests read the published numbers after the cap is set.
    let says = "cannot say whether the gateway conforms: ";
    let report = blocked(&[Fault::ServerError(Op::Published)], true, says).await;
    let blocking = not_passed(&report);
    assert!(!blocking.is_empty());
    let errored = blocking
        .iter()
        .all(|(_, outcome)| *outcome == Outcome::Errored);
    assert!(errored, "{blocking:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_missing_credential_leaves_it_unsaid() {
    let says = "cannot say whether the gateway conforms: 2 tests got no verdict\n";
    let report = blocked(&[], false, says).await;
    let not_run = [("C7", Outcome::NotRun), ("I7", Outcome::NotRun)];
    assert_eq!(not_passed(&report), not_run);
}

#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_is_no_test_instance_leaves_it_unsaid() {
    let says = "cannot say whether the gateway conforms: ";
    blocked(&[Fault::NotATestInstance], true, says).await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_has_built_nothing_does_not_conform() {
    let says = "the gateway does not conform: ";
    blocked(&[Fault::NothingBuilt], true, says).await;
}

#[test]
fn i18_and_i19_need_a_model_stand_in() {
    let registry = Registry::standard().unwrap();
    let undriven: Vec<_> = registry
        .tests()
        .iter()
        .filter(|t| t.list == List::Interface)
        .filter_map(|t| match t.status {
            Status::NotDrivable(why) => Some((t.id, why.contains("model provider"))),
            _ => None,
        })
        .collect();
    assert_eq!(undriven, [("I18", true), ("I19", true)]);
}
