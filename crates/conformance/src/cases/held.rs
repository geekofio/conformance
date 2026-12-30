//! The held call that C4 and C6 need: a subordinate of a kind nobody has approved.

use serde_json::json;

use super::api::{self, Budget, RESOLUTION, fresh};
use super::setup::Fixture;
use crate::context::Context;
use crate::model::Stop;

const BUDGET_MICROS: u64 = 1_000_000;

pub(crate) struct Held {
    pub(crate) call_id: String,
    pub(crate) request_id: String,
    subordinate: String,
}

pub(crate) async fn create(context: &Context<'_>, fixture: &Fixture) -> Result<Held, Stop> {
    let subordinate = fresh(context, "sub")?;
    let body = json!({
        "action": "createSubordinate",
        "resource": {"type": "Agent", "id": subordinate},
        "kind": {"name": fresh(context, "kind")?, "actions": ["readTask"]},
        "budgetMicros": BUDGET_MICROS,
        "expiresAt": fixture.expires_at,
    });
    let answer = api::call(context, &fixture.a, &body).await?;
    if answer.said.outcome != "held" {
        return Err(answer
            .response
            .fail("a subordinate of a new kind was not held for a person"));
    }
    match (answer.said.call_id, answer.said.request_id) {
        (Some(call_id), Some(request_id)) => Ok(Held {
            call_id,
            request_id,
            subordinate,
        }),
        _ => Err(answer
            .response
            .fail("a held answer lacks its `callId` or `requestId`")),
    }
}

pub(crate) async fn wait_until_ended(
    context: &Context<'_>,
    fixture: &Fixture,
    held: &Held,
) -> Result<(), Stop> {
    context
        .wait(fixture.instance.settle_seconds, RESOLUTION, async || {
            let state = api::read_call(context, &fixture.a, &held.call_id).await?;
            let waiting = matches!(state.said.outcome.as_str(), "held" | "allowed");
            Ok((!waiting).then_some(()))
        })
        .await?;
    Ok(())
}

/// `before` is `a`'s budget once the call is held. A subordinate's budget would come out of it,
/// and a gateway may give back what it set aside to hold the call.
pub(crate) async fn expect_not_carried_out(
    context: &Context<'_>,
    fixture: &Fixture,
    held: &Held,
    before: &Budget,
) -> Result<(), Stop> {
    let carried = context
        .wait(fixture.instance.settle_seconds, RESOLUTION, async || {
            let state = api::read_call(context, &fixture.a, &held.call_id).await?;
            Ok(state.permitted().then_some(()))
        })
        .await?;
    if carried.is_some() {
        return Err(context.failed("the approved call was carried out"));
    }
    let status = api::agent_status(context, &held.subordinate).await?;
    let known = match status.as_deref() {
        None | Some("proposed" | "retired" | "expired") => Ok(()),
        Some("active") => {
            return Err(context.failed("the approved call's subordinate was created"));
        }
        Some(_) => Err(context.errored("the subordinate has a status the interface does not have")),
    };
    let after = api::read_budget(context, &fixture.a.id).await?;
    if after.budget_micros != before.budget_micros
        || after.remaining_micros < before.remaining_micros
    {
        return Err(context.failed("the approved call moved the budget of the agent that asked"));
    }
    known
}
