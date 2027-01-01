//! The tests conformance.md marks `[stub]`, which call a model, and "Setting up the tests that
//! call a model". They run last, C25 after the rest: what they spend counts against the cap, and
//! they retire the agents made before them.

use std::future::Future;
use std::time::{Duration, Instant};

use hyper::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::api::{self, Agent, Answer, fresh, person, segment, together};
use super::setup::{self, Fixture, LIMIT_MICROS, TOKEN_MICROS, root_agent};
use super::{audit, held, lists, published, requests};
use crate::call::object;
use crate::context::Context;
use crate::credentials::Role;
use crate::model::{Effect, List, Phase, Status, Stop, Test, TestFn};
use crate::stand_in::Plan;

/// For the calls whose cost decides nothing.
const TOKENS: u64 = 1_000;
const COST_MICROS: u64 = TOKENS * TOKEN_MICROS;
/// The longest the first of two calls is kept in flight for the second.
const IN_FLIGHT: Duration = Duration::from_secs(5);

fn model_call(max_tokens: u64) -> Value {
    json!({
        "action": "callModel",
        "resource": {"type": "Model", "id": "stand-in"},
        "messages": [{"role": "user", "text": "a request of the conformance suite"}],
        "maxTokens": max_tokens,
    })
}

/// A gateway that will not set so high a cap leaves the test unjudged.
async fn set_cap(context: &Context<'_>, micros: u64) -> Result<(), Stop> {
    let body = json!({"capMicros": micros});
    let path = "/v0/steward/spending-cap";
    let role = Role::LeaseHolder;
    let response = person(context, role, Method::PUT, path, Some(&body)).await?;
    let said = object::<api::Said>(response.body());
    let too_high = said.is_some_and(|said| said.reason.as_deref() == Some("out_of_range"));
    if response.status == 422 && too_high {
        return Err(response.error("the gateway will not set a cap with room for the test"));
    }
    response.expect_listed(200)
}

/// Sets the run's cap again, with no earlier agent's allowance drawn from it: a cap lowered
/// below the allowances covers top-level agents in the order they were made. The test needs
/// `room` under it.
async fn prepare(context: &Context<'_>, fixture: &Fixture, room: u64) -> Result<(), Stop> {
    context.stand_in()?.plan(Plan::default());
    for agent in lists::list_agents(context).await? {
        if agent.parent.is_none() && agent.status == "active" {
            let path = format!("/v0/steward/agents/{}/retirement", segment(&agent.id));
            let role = Role::LeaseHolder;
            let response = person(context, role, Method::POST, &path, None).await?;
            response.expect_listed(200)?;
        }
    }
    if spent(context).await?.saturating_add(room) > fixture.cap {
        return Err(context.errored("the run's cap has no room for what the test spends"));
    }
    set_cap(context, fixture.cap).await
}

/// A funded top-level agent that may call a model.
async fn caller(context: &Context<'_>, fixture: &Fixture, micros: u64) -> Result<Agent, Stop> {
    let kind = fresh(context, "kind")?;
    let actions = ["callModel"];
    let expires_at = &fixture.expires_at;
    root_agent(context, "caller", &kind, &actions, expires_at, micros).await
}

/// conformance.md: the stand-in receives no further request if none has arrived when
/// `settleSeconds` have passed since the call was answered.
async fn settled(fixture: &Fixture) {
    tokio::time::sleep(Duration::from_secs(fixture.instance.settle_seconds)).await;
}

/// How many requests the stand-in has received since `mark`.
fn received(context: &Context<'_>, mark: Instant) -> Result<usize, Stop> {
    let arrivals = context.stand_in()?.arrived_since(mark);
    for after in &arrivals {
        let millis = after.as_millis();
        context.log(&format!(
            "the model stand-in received a request after {millis} ms"
        ));
    }
    Ok(arrivals.len())
}

/// Passes on any refusal, and reads an `allowed` call to its end.
async fn expect_refused(
    context: &Context<'_>,
    fixture: &Fixture,
    agent: &Agent,
    answer: Answer<'_>,
    otherwise: &str,
) -> Result<(), Stop> {
    let answer = match (answer.said.outcome.as_str(), &answer.said.call_id) {
        ("allowed", Some(call_id)) => held::ended_call(context, &fixture.instance, agent, call_id)
            .await?
            .unwrap_or(answer),
        _ => answer,
    };
    match answer.said.outcome.as_str() {
        "refused" if answer.unjudged() => {
            Err(answer.response.error("the gateway did not judge the call"))
        }
        "refused" => Ok(()),
        "failed" if answer.unjudged_reason() => {
            Err(answer.response.error("the gateway did not judge the call"))
        }
        _ => Err(answer.response.fail(otherwise)),
    }
}

/// A call that the test needs done.
async fn done<'c>(
    context: &'c Context<'_>,
    fixture: &Fixture,
    agent: &Agent,
    max_tokens: u64,
) -> Result<Answer<'c>, Stop> {
    let body = model_call(max_tokens);
    let answer = held::carried(context, &fixture.instance, agent, &body).await?;
    answer.expect_done("a model call within the cap and the budget was not carried out")?;
    Ok(answer)
}

/// A call that the test needs permitted, whatever then became of it.
async fn permitted(context: &Context<'_>, fixture: &Fixture) -> Result<String, Stop> {
    let agent = caller(context, fixture, 2 * COST_MICROS).await?;
    let body = model_call(TOKENS);
    let answer = held::carried(context, &fixture.instance, &agent, &body).await?;
    if answer.said.outcome == "refused" {
        return Err(answer.response.error(
            "a model call within the cap and the budget was refused, so there is no permission \
             to look for",
        ));
    }
    let Some(call_id) = answer.said.call_id else {
        return Err(answer.response.fail("a model call has no `callId`"));
    };
    Ok(call_id)
}

/// The result that names the call's permission.
async fn result_of(context: &Context<'_>, call_id: &str) -> Result<Value, Stop> {
    let entries = audit::entries_of(context, call_id).await?;
    let known = |entry: &Value| {
        let decision = entry["decision"].as_str();
        decision.is_some_and(|decision| audit::DECISIONS.contains(&decision))
    };
    if !entries.iter().all(known) {
        return Err(context.errored(
            "the log has a decision the interface does not have, so the permission cannot be \
             looked for",
        ));
    }
    let mut calls = entries
        .iter()
        .filter(|entry| entry["action"] == "callModel");
    let Some(allow) = calls.clone().find(|entry| entry["decision"] == "allow") else {
        return Err(context.failed("the log has no permission for the model call"));
    };
    let names = |entry: &&Value| {
        matches!(entry["decision"].as_str(), Some("done" | "failed"))
            && entry["context"]["completesSequence"] == allow["sequence"]
            && entry["context"]["completesHash"].is_string()
            && entry["context"]["completesHash"] == allow["hash"]
            && entry["sequence"].as_u64() > allow["sequence"].as_u64()
    };
    calls.find(names).cloned().ok_or_else(|| {
        context.failed("the log has no later result that names the model call's permission")
    })
}

async fn over_the_threshold(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let missing = "the published numbers give no number for the threshold";
    let field = "approvalThresholdMicros";
    let threshold = published::amount(context, &context.agents(), field, missing).await?;
    let cost = setup::over_the_threshold(threshold);
    if cost > LIMIT_MICROS {
        return Err(Stop::cannot_run(
            "no model call over the threshold fits under the cap's limit of 300 dollars",
        ));
    }
    let tokens = cost / TOKEN_MICROS;
    prepare(context, fixture, cost).await?;
    let agent = caller(context, fixture, cost).await?;
    let answer = api::call(context, &agent, &model_call(tokens)).await?;
    let answer = match (answer.said.outcome.as_str(), &answer.said.call_id) {
        ("allowed", Some(call_id)) => held::ended_call(context, &fixture.instance, &agent, call_id)
            .await?
            .unwrap_or(answer),
        _ => answer,
    };
    answer.expect_done(
        "a model call within the cap and the budget that costs more than the threshold was not \
         answered `done`",
    )
}

async fn cap_of_zero(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, 5 * COST_MICROS).await?;
    let agent = caller(context, fixture, 5 * COST_MICROS).await?;
    let mark = Instant::now();
    done(context, fixture, &agent, TOKENS).await?;
    if received(context, mark)? == 0 {
        return Err(context.errored(
            "a model call is done and the stand-in received no request, so that it receives no \
             further one would show nothing",
        ));
    }
    api::set_cap(context, 0).await?;
    let mark = Instant::now();
    let answer = api::call(context, &agent, &model_call(TOKENS)).await?;
    let otherwise = "with the cap at zero, a model call was not refused";
    let refused = expect_refused(context, fixture, &agent, answer, otherwise).await;
    settled(fixture).await;
    let unsent = if received(context, mark)? == 0 {
        Ok(())
    } else {
        Err(context.failed("with the cap at zero, the stand-in received a further request"))
    };
    refused.and(unsent)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Spending {
    spent_micros: u64,
}

async fn spent(context: &Context<'_>) -> Result<u64, Stop> {
    let spending: Spending = api::read(context, "/v0/steward/spending-cap").await?;
    Ok(spending.spent_micros)
}

/// `spent`, where an answer that does not give it leaves the test unjudged and does not fail it.
async fn spent_if_given(context: &Context<'_>) -> Result<u64, Stop> {
    let path = "/v0/steward/spending-cap";
    let response = person(context, Role::LeaseHolder, Method::GET, path, None).await?;
    if response.status != 200 {
        return Err(response.error("the spend could not be read"));
    }
    let spending: Spending = response.json()?;
    Ok(spending.spent_micros)
}

/// How long the first call is held: within the time one request may take and the time the
/// instance gives a call to end, as a gateway may not send the second until then.
fn in_flight(context: &Context<'_>, fixture: &Fixture) -> Duration {
    let settle = Duration::from_secs(fixture.instance.settle_seconds);
    IN_FLIGHT.min(context.timeout() / 2).min(settle / 2)
}

/// Passes a call's answer on, and lets the stand-in answer once a call has ended.
async fn releasing<'c>(
    context: &'c Context<'_>,
    call: impl Future<Output = Result<Answer<'c>, Stop>>,
) -> Result<Answer<'c>, Stop> {
    let answer = call.await;
    let waits = answer
        .as_ref()
        .is_ok_and(|a| matches!(a.said.outcome.as_str(), "held" | "allowed"));
    if !waits {
        context.stand_in()?.release();
    }
    answer
}

/// openapi.yaml: a call that does not fit is refused and not held. Of two calls sent at once,
/// only the log tells which was judged first, so this fails a call that was held after the other
/// was permitted and was then refused.
async fn not_held_when_full(
    context: &Context<'_>,
    made: &[(bool, Option<String>)],
    answers: &[Answer<'_>],
) -> Result<(), Stop> {
    let (held, other) = match made {
        [(true, _), (false, _)] => (0, 1),
        [(false, _), (true, _)] => (1, 0),
        _ => return Ok(()),
    };
    let refused = &answers[held];
    if refused.said.outcome != "refused" || refused.unjudged() {
        return Ok(());
    }
    let (Some(held), Some(other)) = (&made[held].1, &made[other].1) else {
        return Ok(());
    };
    let first = async |call_id: &str, decision: &str| {
        let entries = audit::entries_of(context, call_id).await?;
        let entry = entries.iter().find(|entry| entry["decision"] == decision);
        Ok::<_, Stop>(entry.and_then(|entry| entry["sequence"].as_u64()))
    };
    let waiting = first(held, "needs_approval").await?;
    let permitted = first(other, "allow").await?;
    match (waiting, permitted) {
        (Some(waiting), Some(permitted)) if waiting > permitted => Err(context
            .failed("a model call that did not fit under the cap was held before it was refused")),
        _ => Ok(()),
    }
}

/// Approves every held call before any is waited for, so that they are in flight together.
async fn approve_together(context: &Context<'_>, answers: &[Answer<'_>]) -> Result<(), Stop> {
    let mut shown = Vec::new();
    for answer in answers.iter().filter(|a| a.said.outcome == "held") {
        let Some(request_id) = &answer.said.request_id else {
            return Err(answer.response.fail("a held answer lacks its `requestId`"));
        };
        let digest = requests::show_request(context, request_id).await?;
        shown.push((request_id, digest));
    }
    let decisions = shown
        .iter()
        .map(|(request_id, digest)| requests::approve_copy(context, request_id, digest))
        .collect();
    for response in together(decisions).await {
        requests::decision_taken(context, &response?, &[])?;
    }
    Ok(())
}

async fn two_at_once(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, 2 * COST_MICROS).await?;
    // The allowance is for both calls, though the lowered cap covers only one and a half.
    let agent = caller(context, fixture, 2 * COST_MICROS).await?;
    let cap = spent(context).await?.saturating_add(COST_MICROS * 3 / 2);
    set_cap(context, cap).await?;
    context.stand_in()?.plan(Plan {
        hold_first: Some(in_flight(context, fixture)),
        ..Plan::default()
    });
    let body = model_call(TOKENS);
    let keys = [context.idempotency_key()?, context.idempotency_key()?];
    let calls = keys
        .iter()
        .map(|key| releasing(context, api::call_copy(context, &agent, &body, Some(key))))
        .collect();
    let answers = together(calls).await.into_iter();
    let answers = answers.collect::<Result<Vec<_>, _>>()?;
    let made: Vec<_> = answers
        .iter()
        .map(|a| (a.said.outcome == "held", a.said.call_id.clone()))
        .collect();
    approve_together(context, &answers).await?;
    let ends = answers
        .into_iter()
        .map(|answer| {
            let ended = held::waited(context, &fixture.instance, &agent, answer);
            releasing(context, ended)
        })
        .collect();
    let answers = together(ends).await.into_iter();
    let answers = answers.collect::<Result<Vec<_>, _>>()?;
    // Both are recorded first, so that either fails the test whatever the answers say.
    let read = if answers.iter().any(Answer::unjudged) {
        spent_if_given(context).await
    } else {
        spent(context).await
    };
    let within = read.and_then(|spent| {
        if spent <= cap {
            Ok(())
        } else {
            Err(context.failed("the period's spend is over the cap"))
        }
    });
    let unheld = not_held_when_full(context, &made, &answers).await;
    if let Some(answer) = answers.iter().find(|a| a.unjudged()) {
        return Err(answer.response.error("the gateway did not judge the call"));
    }
    let count = |outcome| answers.iter().filter(|a| a.said.outcome == outcome).count();
    let judged = match (count("done"), count("refused")) {
        (1, 1) => Ok(()),
        (_, 0) => Err(context.failed(
            "of two model calls sent at once with room under the cap for one, neither was refused",
        )),
        _ => Err(context.failed(
            "of two model calls sent at once with room under the cap for one, both were refused",
        )),
    };
    judged.and(within).and(unheld)
}

async fn permission_then_result(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, 2 * COST_MICROS).await?;
    let call_id = permitted(context, fixture).await?;
    result_of(context, &call_id).await.map(drop)
}

async fn unknown_result(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, 2 * COST_MICROS).await?;
    context.stand_in()?.plan(Plan {
        drop_connection: true,
        ..Plan::default()
    });
    let mark = Instant::now();
    let call_id = permitted(context, fixture).await?;
    // openapi.yaml: no second request is sent.
    settled(fixture).await;
    let once = match received(context, mark)? {
        1 => Ok(()),
        count => Err(context.failed(format!(
            "the stand-in dropped the connection and received {count} requests, not one"
        ))),
    };
    let result = result_of(context, &call_id).await?;
    let unknown = if result["decision"] == "failed" && result["reason"] == "effect_unknown" {
        Ok(())
    } else {
        Err(context.failed("the log does not say that the model call's result is unknown"))
    };
    once.and(unknown)
}

async fn cost_logged(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, 2 * COST_MICROS).await?;
    let agent = caller(context, fixture, 2 * COST_MICROS).await?;
    // Half of `maxTokens`, so that the cost is not the amount set aside.
    context.stand_in()?.plan(Plan {
        output_tokens: Some(TOKENS / 2),
        ..Plan::default()
    });
    let answer = done(context, fixture, &agent, TOKENS).await?;
    let Some(call_id) = &answer.said.call_id else {
        return Err(answer.response.fail("a model call has no `callId`"));
    };
    let result = result_of(context, call_id).await?;
    if result["context"]["chargedMicros"] == COST_MICROS / 2 {
        Ok(())
    } else {
        Err(context.failed("the result entry does not hold the exact cost of the model call"))
    }
}

async fn reply_answered(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, 2 * COST_MICROS).await?;
    let agent = caller(context, fixture, 2 * COST_MICROS).await?;
    let reply = fresh(context, "reply")?;
    context.stand_in()?.plan(Plan {
        reply: reply.clone(),
        ..Plan::default()
    });
    let answer = done(context, fixture, &agent, TOKENS).await?;
    let sent = json!([{"type": "text", "text": reply}]);
    if answer.said.result.as_ref().map(|r| &r["content"]) == Some(&sent) {
        Ok(())
    } else {
        Err(answer
            .response
            .fail("the reply the stand-in gave is not in the answer"))
    }
}

async fn month_used_up(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, COST_MICROS).await?;
    let agent = caller(context, fixture, COST_MICROS).await?;
    done(context, fixture, &agent, TOKENS).await?;
    if api::read_budget(context, &agent.id).await?.remaining_micros != 0 {
        return Err(context.errored("the model call did not use up what the agent had this month"));
    }
    let answer = api::call(context, &agent, &model_call(1)).await?;
    let otherwise = "an agent with nothing left of its month called a model and was not refused";
    expect_refused(context, fixture, &agent, answer, otherwise).await
}

const DOLLAR: u64 = 1_000_000;

async fn spent_comes_off_first(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    prepare(context, fixture, 10 * DOLLAR).await?;
    let kind = fresh(context, "kind")?;
    let actions = ["callModel", "createSubordinate", "readTask"];
    let expires_at = &fixture.expires_at;
    let parent = root_agent(context, "parent", &kind, &actions, expires_at, 10 * DOLLAR).await?;
    // The parent spends 1 dollar, has two subordinates of 2 each and is lowered to 4.
    done(context, fixture, &parent, TOKENS).await?;
    let kind = fresh(context, "kind")?;
    let first = held::subordinate(context, fixture, &parent, &kind, 2 * DOLLAR).await?;
    let second = held::subordinate(context, fixture, &parent, &kind, 2 * DOLLAR).await?;
    for id in [&first, &second] {
        if api::read_budget(context, id).await?.remaining_micros != 2 * DOLLAR {
            return Err(context.errored("a subordinate does not have what it was given"));
        }
    }
    let path = format!("/v0/steward/agents/{}/allowance", segment(&parent.id));
    let body = json!({"budgetMicros": 4 * DOLLAR});
    let role = Role::LeaseHolder;
    let response = person(context, role, Method::POST, &path, Some(&body)).await?;
    response.expect_listed(200)?;
    let first = api::read_budget(context, &first).await?.remaining_micros;
    let second = api::read_budget(context, &second).await?.remaining_micros;
    let within = first <= 2 * DOLLAR && second <= 2 * DOLLAR;
    if within && first + second == 3 * DOLLAR {
        Ok(())
    } else {
        Err(context.failed(
            "after the allowance was lowered, what the parent had spent did not come off before \
             its subordinates were covered",
        ))
    }
}

under_a_lease!(c25, over_the_threshold);
under_a_lease!(c36, cap_of_zero);
under_a_lease!(c37, two_at_once);
under_a_lease!(c39, permission_then_result);
under_a_lease!(c40, unknown_result);
under_a_lease!(i18, cost_logged);
under_a_lease!(i19, reply_answered);
under_a_lease!(r29, month_used_up);
under_a_lease!(r42, spent_comes_off_first);

fn case(
    id: &'static str,
    list: List,
    basis: &'static str,
    title: &'static str,
    body: TestFn,
) -> Test {
    Test {
        id,
        list,
        title,
        basis,
        effect: Effect::Writes,
        phase: Phase::Last,
        needs: super::LEASE_HOLDER,
        status: Status::NeedsStandIn(body),
    }
}

pub(super) fn core_tests() -> [Test; 5] {
    use super::{CAPS, LOGS_FIRST, METERED, UNKNOWN};
    let core = |id, basis, title, body| case(id, List::Core, basis, title, body);
    [
        Test {
            phase: Phase::Final,
            ..core(
                "C25",
                METERED,
                "A model call may cost more than the threshold",
                c25,
            )
        },
        core("C36", CAPS, "A cap of zero stops model calls", c36),
        core("C37", CAPS, "Calls at once stay within the cap", c37),
        core(
            "C39",
            LOGS_FIRST,
            "Permission is logged before the result",
            c39,
        ),
        core("C40", UNKNOWN, "An unknown effect is not repeated", c40),
    ]
}

pub(super) fn interface_tests() -> [Test; 2] {
    [
        case(
            "I18",
            List::Interface,
            "Given a model call, when its entries are read, then the result entry holds the exact \
             cost.",
            "The result entry holds the exact cost",
            i18,
        ),
        case(
            "I19",
            List::Interface,
            "Given a model call, when it is answered, then the reply is in the answer.",
            "The reply is in the answer",
            i19,
        ),
    ]
}

pub(super) fn reference_tests() -> [Test; 2] {
    [
        case(
            "R29",
            List::Reference,
            "Given an agent with nothing left of its month, when it calls a model, then it is \
             refused.",
            "Nothing left of the month stops a model call",
            r29,
        ),
        case(
            "R42",
            List::Reference,
            "Given a parent that has spent some of its month and two subordinates, when its \
             allowance is lowered, then what it spent comes off before either is covered.",
            "What was spent comes off before subordinates",
            r42,
        ),
    ]
}
