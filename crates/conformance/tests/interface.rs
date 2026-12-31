//! I1 to I19 against a gateway that does what the interface says, and against one that breaks it
//! in one way at a time.

mod common;
#[macro_use]
mod gateway;

use std::time::Duration;

use gateway::harness::{config, outcomes};
use gateway::{Fault, Gateway, Slip};
use geekofio_conformance::{List, Outcome, Registry, Report, Status, run};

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
async fn caught(slip: Fault, id: &str, reason: &str, split: bool) {
    let gateway = if split {
        Gateway::start_split(&[slip])
    } else {
        Gateway::start(&[slip])
    };
    let report = report(&gateway, &[List::Interface], &[id]).await;
    assert_eq!(
        outcomes(&report),
        [(id, Outcome::Failed)],
        "{slip:?}: {report:#?}"
    );
    assert_eq!(report.exit_code(), 1);
    assert!(!report.conforms);
    let given = report.tests[0].reason.as_deref().unwrap();
    assert!(given.contains(reason), "{slip:?}: {given}");
    assert_eq!(gateway.lease_state(), "current");
}

macro_rules! slips {
    ($($name:ident: $slip:expr => $id:literal, $reason:literal;)*) => {$(
        #[tokio::test(flavor = "current_thread")]
        async fn $name() {
            caught(Fault::Slips($slip), $id, $reason, false).await;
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
        Slip::FundsSubordinateCopiesInFlight => "I3", "did not change the budget once";
    funds_a_top_level_agent_for_each_copy_in_flight:
        Slip::FundsAgentCopiesInFlight => "I3", "did not change the budget once";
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
        Slip::ReusesASubordinatesId => "I13", "an agent creating under the id";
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
async fn verifies_from_a_changed_head() {
    caught(Fault::VerifiesAnything, "I16", "was answered 200", false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn calls_a_changed_head_a_conflict() {
    let reason = "was answered 409 `conflict`";
    caught(Fault::CallsAMismatchAConflict, "I16", reason, false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn serves_a_persons_path_at_the_agents_url() {
    let slip = Fault::Slips(Slip::ServesStewardToAgents);
    caught(slip, "I8", "at the agents' base URL", true).await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_gateway_that_does_what_the_lists_say_conforms() {
    let lists = [List::Core, List::Interface];
    for split in [false, true] {
        let gateway = if split {
            Gateway::start_split(&[])
        } else {
            Gateway::start(&[])
        };
        let report = report(&gateway, &lists, &[]).await;
        let interface: Vec<_> = came_to(&report).split_off(40);
        assert_eq!(interface, expected(split), "{report:#?}");
        assert!(report.conforms, "{report:#?}");
        assert_eq!(report.exit_code(), 0);
        let undriven = if split { 7 } else { 8 };
        assert_eq!(report.not_drivable, undriven);
        let line = format!(
            "the gateway conforms: every core and interface test the suite can drive passed; \
             {undriven} cannot be driven, so they are not checked\n"
        );
        assert!(report.to_text().contains(&line), "{}", report.to_text());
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
        &[Fault::ReservesWhileHeld],
        &[Fault::RewritesAgents],
    ] {
        let gateway = Gateway::start(faults);
        let report = report(&gateway, &[List::Interface], &[]).await;
        assert_eq!(came_to(&report), expected(false), "{faults:?}: {report:#?}");
    }
}

/// A run of less than both lists, or of a gateway that fails or has not built one test, never
/// says `conforms`.
#[tokio::test(flavor = "current_thread")]
async fn only_both_lists_passed_whole_conform() {
    let gateway = Gateway::start(&[]);
    for (lists, filter) in [
        (&[List::Core][..], &[][..]),
        (&[List::Interface], &[]),
        (&[List::Core, List::Interface], &["C21", "I15"]),
    ] {
        let report = report(&gateway, lists, filter).await;
        assert!(!report.conforms, "{lists:?} {filter:?}");
        assert!(!report.to_text().contains("conforms"));
    }
    let lists = [List::Core, List::Interface];
    // One failed test, and then a gateway that has built nothing.
    for fault in [Fault::Slips(Slip::BreaksTheChain), Fault::NothingBuilt] {
        let gateway = Gateway::start(&[fault]);
        let report = report(&gateway, &lists, &[]).await;
        assert!(!report.conforms, "{fault:?}");
        assert_ne!(report.exit_code(), 0);
    }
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
