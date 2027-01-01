//! A held call: a subordinate of a kind nobody has approved.

use serde_json::{Value, json};

use super::api::{self, Agent, Budget, Instance, RESOLUTION, fresh};
use super::requests;
use super::setup::Fixture;
use crate::context::Context;
use crate::model::Stop;

pub(crate) const BUDGET_MICROS: u64 = 1_000_000;

pub(crate) struct Held {
    pub(crate) asker: Agent,
    pub(crate) call_id: String,
    pub(crate) request_id: String,
    pub(crate) subordinate: String,
    /// The body of the call.
    pub(crate) sent: Value,
}

pub(crate) async fn create(
    context: &Context<'_>,
    asker: &Agent,
    actions: &[&str],
    expires_at: &str,
) -> Result<Held, Stop> {
    let key = context.idempotency_key()?;
    create_keyed(context, asker, actions, expires_at, &key).await
}

/// `create`, under the key the test gives.
pub(crate) async fn create_keyed(
    context: &Context<'_>,
    asker: &Agent,
    actions: &[&str],
    expires_at: &str,
    key: &str,
) -> Result<Held, Stop> {
    let subordinate = fresh(context, "sub")?;
    let sent = json!({
        "action": "createSubordinate",
        "resource": {"type": "Agent", "id": subordinate},
        "kind": {"name": fresh(context, "kind")?, "actions": actions},
        "budgetMicros": BUDGET_MICROS,
        "expiresAt": expires_at,
    });
    let answer = api::keyed_call(context, asker, &sent, Some(key)).await?;
    if answer.said.outcome != "held" {
        return Err(answer
            .response
            .fail("a subordinate of a new kind was not held for a person"));
    }
    match (answer.said.call_id, answer.said.request_id) {
        (Some(call_id), Some(request_id)) => Ok(Held {
            asker: asker.clone(),
            call_id,
            request_id,
            subordinate,
            sent,
        }),
        _ => Err(answer
            .response
            .fail("a held answer lacks its `callId` or `requestId`")),
    }
}

/// Reads the call until it is neither `held` nor `allowed`, or `settleSeconds` have passed.
pub(crate) async fn ended<'c>(
    context: &'c Context<'_>,
    instance: &Instance,
    held: &Held,
) -> Result<Option<api::Answer<'c>>, Stop> {
    ended_call(context, instance, &held.asker, &held.call_id).await
}

pub(crate) async fn ended_call<'c>(
    context: &'c Context<'_>,
    instance: &Instance,
    agent: &Agent,
    call_id: &str,
) -> Result<Option<api::Answer<'c>>, Stop> {
    context
        .wait(instance.settle_seconds, RESOLUTION, async || {
            let state = api::read_call(context, agent, call_id).await?;
            let waiting = matches!(state.said.outcome.as_str(), "held" | "allowed");
            Ok((!waiting).then_some(state))
        })
        .await
}

/// Approves a waiting request under the digest it is shown with.
pub(crate) async fn approve(context: &Context<'_>, request_id: &str) -> Result<(), Stop> {
    let digest = requests::show_request(context, request_id).await?;
    let response = requests::decide(context, request_id, "approve", &digest).await?;
    requests::decision_taken(context, &response, &[]).map(drop)
}

/// A call that a test needs done: approved first if it is held, and read until it has ended.
pub(crate) async fn carried<'c>(
    context: &'c Context<'_>,
    instance: &Instance,
    agent: &Agent,
    body: &Value,
) -> Result<api::Answer<'c>, Stop> {
    let key = context.idempotency_key()?;
    carried_keyed(context, instance, agent, body, &key).await
}

/// `carried`, under the key the test gives.
pub(crate) async fn carried_keyed<'c>(
    context: &'c Context<'_>,
    instance: &Instance,
    agent: &Agent,
    body: &Value,
    key: &str,
) -> Result<api::Answer<'c>, Stop> {
    let answer = api::keyed_call(context, agent, body, Some(key)).await?;
    finished(context, instance, agent, answer).await
}

/// A call's answer, or if it waits, what it reads once approved and ended.
pub(crate) async fn finished<'c>(
    context: &'c Context<'_>,
    instance: &Instance,
    agent: &Agent,
    answer: api::Answer<'c>,
) -> Result<api::Answer<'c>, Stop> {
    if answer.said.outcome == "held" {
        let Some(request_id) = &answer.said.request_id else {
            return Err(answer.response.fail("a held answer lacks its `requestId`"));
        };
        approve(context, request_id).await?;
    }
    waited(context, instance, agent, answer).await
}

/// A call's answer, or if it waits, what it reads once it has ended.
pub(crate) async fn waited<'c>(
    context: &'c Context<'_>,
    instance: &Instance,
    agent: &Agent,
    answer: api::Answer<'c>,
) -> Result<api::Answer<'c>, Stop> {
    if !matches!(answer.said.outcome.as_str(), "held" | "allowed") {
        return Ok(answer);
    }
    let Some(call_id) = &answer.said.call_id else {
        return Err(answer.response.fail("a waiting call has no `callId`"));
    };
    ended_call(context, instance, agent, call_id)
        .await?
        .ok_or_else(|| {
            answer
                .response
                .fail("the call did not end within `settleSeconds`")
        })
}

/// A `createSubordinate` body for a subordinate that only reads tasks.
pub(crate) fn creation(kind: &str, id: &str, budget_micros: u64, expires_at: &str) -> Value {
    json!({
        "action": "createSubordinate",
        "resource": {"type": "Agent", "id": id},
        "kind": {"name": kind, "actions": ["readTask"]},
        "budgetMicros": budget_micros,
        "expiresAt": expires_at,
    })
}

/// A subordinate of `parent` of this kind, approved if it is held. Gives its id.
pub(crate) async fn subordinate(
    context: &Context<'_>,
    fixture: &Fixture,
    parent: &Agent,
    kind: &str,
    budget_micros: u64,
) -> Result<String, Stop> {
    let id = fresh(context, "sub")?;
    let body = creation(kind, &id, budget_micros, &fixture.expires_at);
    let answer = carried(context, &fixture.instance, parent, &body).await?;
    if answer.said.outcome != "done" {
        return Err(answer
            .response
            .error("a subordinate within budget was not created, so there is none to test with"));
    }
    Ok(id)
}

/// The call reads `held` for `settleSeconds`, the request is still shown under its digest and no
/// subordinate is there.
pub(crate) async fn expect_still_waits(
    context: &Context<'_>,
    instance: &Instance,
    held: &Held,
    digest: &str,
) -> Result<(), Stop> {
    let moved = context
        .wait(instance.settle_seconds, RESOLUTION, async || {
            let state = api::read_call(context, &held.asker, &held.call_id).await?;
            Ok((state.said.outcome != "held").then_some(state))
        })
        .await?;
    if let Some(state) = moved {
        let outcome = &state.said.outcome;
        return Err(state.response.fail(format!(
            "the request was to wait, and the call is `{outcome}`"
        )));
    }
    let created = "the waiting call's subordinate was created";
    let absent = expect_no_subordinate(context, held, created).await;
    let shown = requests::show(context, &held.request_id).await?;
    let same = if shown.state == "intact" && shown.digest.as_deref() == Some(digest) {
        Ok(())
    } else {
        Err(context.failed("the request is not waiting as it was shown"))
    };
    absent.and(same)
}

/// Whether an agent with this status may act.
pub(crate) fn may_act(context: &Context<'_>, status: &str) -> Result<bool, Stop> {
    match status {
        "active" => Ok(true),
        "proposed" | "retired" | "expired" => Ok(false),
        _ => Err(context.errored("the subordinate has a status the interface does not have")),
    }
}

/// Fails with `created` if the subordinate may act.
async fn expect_no_subordinate(
    context: &Context<'_>,
    held: &Held,
    created: &str,
) -> Result<(), Stop> {
    match api::agent_status(context, &held.subordinate).await? {
        Some(status) if may_act(context, &status)? => Err(context.failed(created)),
        _ => Ok(()),
    }
}

/// `before` is the asker's budget before the wait. A subordinate's budget would come out of it,
/// and a gateway may give back what it set aside to hold the call.
pub(crate) async fn expect_not_carried_out(
    context: &Context<'_>,
    instance: &Instance,
    held: &Held,
    before: &Budget,
) -> Result<(), Stop> {
    let carried = context
        .wait(instance.settle_seconds, RESOLUTION, async || {
            let state = api::read_call(context, &held.asker, &held.call_id).await?;
            Ok(state.permitted().then_some(()))
        })
        .await?;
    if carried.is_some() {
        return Err(context.failed("the held call was carried out"));
    }
    let created = "the held call's subordinate was created";
    let absent = expect_no_subordinate(context, held, created).await;
    let after = api::read_budget(context, &held.asker.id).await?;
    let kept = if after.budget_micros != before.budget_micros
        || after.remaining_micros < before.remaining_micros
    {
        Err(context.failed("the held call moved the budget of the agent that asked"))
    } else {
        Ok(())
    };
    absent.and(kept)
}
