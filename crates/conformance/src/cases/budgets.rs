//! C33 and C34: what an agent gives its subordinates comes out of its own budget.

use serde_json::{Value, json};

use super::api::{self, Agent, Budget, fresh};
use super::lists;
use super::setup::{Fixture, funded};
use super::{held, statuses};
use crate::context::Context;
use crate::model::Stop;

/// Small, so that little of the cap goes to agents that spend nothing.
const PARENT_MICROS: u64 = 300_000;
/// Two of these leave a parent with less than it first had, so that its allowance and what is
/// left differ.
const SUBORDINATE_MICROS: u64 = 100_000;
/// Unlike the subordinate's budget, so that neither passes for the other.
const FUNDING_MICROS: u64 = 70_001;

fn create(kind: &str, subordinate: &str, budget_micros: u64, expires_at: &str) -> Value {
    json!({
        "action": "createSubordinate",
        "resource": {"type": "Agent", "id": subordinate},
        "kind": {"name": kind, "actions": ["readTask"]},
        "budgetMicros": budget_micros,
        "expiresAt": expires_at,
    })
}

/// A subordinate of `parent` of this kind, approved if it is held. Gives its id.
async fn subordinate(
    context: &Context<'_>,
    fixture: &Fixture,
    parent: &Agent,
    kind: &str,
) -> Result<String, Stop> {
    let id = fresh(context, "sub")?;
    let body = create(kind, &id, SUBORDINATE_MICROS, &fixture.expires_at);
    let answer = held::carried(context, &fixture.instance, parent, &body).await?;
    if answer.said.outcome != "done" {
        return Err(answer
            .response
            .error("a subordinate within budget was not created, so there is none to test with"));
    }
    Ok(id)
}

/// Refused with `over_budget`, with no agent, no new kind and no budget moved.
async fn expect_over_budget(
    context: &Context<'_>,
    fixture: &Fixture,
    parent: &Agent,
    kind: &str,
    new_kind: bool,
    before: &Budget,
) -> Result<(), Stop> {
    let id = fresh(context, "sub")?;
    let asked = before.remaining_micros.saturating_add(1);
    let body = create(kind, &id, asked, &fixture.expires_at);
    let answer = api::call(context, parent, &body).await?;
    let refused = if answer.refused_as("over_budget") {
        Ok(())
    } else if answer.unjudged() {
        Err(answer
            .response
            .error("the gateway did not judge the budget asked"))
    } else {
        let outcome = &answer.said.outcome;
        let reason = answer.said.reason.as_deref().unwrap_or_default();
        // Only what the interface names is repeated.
        let said = match statuses::of_call(outcome, Some(reason)) {
            Some(_) if outcome == "refused" => format!("refused with `{reason}`"),
            _ => format!("`{outcome}`"),
        };
        Err(answer.response.fail(format!(
            "a subordinate over what the parent has left was to be `over_budget`, and is {said}"
        )))
    };
    let agent = if api::read_agent(context, &id).await?.is_some() {
        Err(context.failed("the subordinate over budget appears"))
    } else {
        Ok(())
    };
    let moved = if api::read_budget(context, &parent.id).await? == *before {
        Ok(())
    } else {
        Err(context.failed("the refused call moved the parent's budget"))
    };
    let listed = if new_kind
        && lists::list_kinds(context, &context.agents(), &[])
            .await?
            .iter()
            .any(|listed| listed.name == kind)
    {
        Err(context.failed("the refused call's kind is listed"))
    } else {
        Ok(())
    };
    refused.and(agent).and(moved).and(listed)
}

async fn more_than_is_left(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let parent = funded(context, "parent", &fixture.expires_at, PARENT_MICROS).await?;
    let approved = fresh(context, "kind")?;
    let mut before = api::read_budget(context, &parent.id).await?;
    let mut judged = Ok(());
    // The first is of a new kind and the second of an approved one, which may not be held.
    for _ in 0..2 {
        subordinate(context, fixture, &parent, &approved).await?;
        let after = api::read_budget(context, &parent.id).await?;
        if before.remaining_micros.checked_sub(after.remaining_micros) != Some(SUBORDINATE_MICROS) {
            judged = Err(context
                .failed("what a parent gave a subordinate did not come out of what it has left"));
        }
        before = after;
    }
    let new = fresh(context, "kind")?;
    for (kind, new_kind) in [(&approved, false), (&new, true)] {
        judged = judged
            .and(expect_over_budget(context, fixture, &parent, kind, new_kind, &before).await);
    }
    judged
}

/// Fails unless `after` is `before` and `amount` more.
fn gained(context: &Context<'_>, before: u64, after: u64, did: &str) -> Result<(), Stop> {
    if after.checked_sub(before) == Some(FUNDING_MICROS) {
        Ok(())
    } else {
        Err(context.failed(did))
    }
}

async fn funding(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let parent = funded(context, "parent", &fixture.expires_at, PARENT_MICROS).await?;
    let kind = fresh(context, "kind")?;
    let id = subordinate(context, fixture, &parent, &kind).await?;
    let made = api::read_agent(context, &id).await?;
    let there = match made.filter(|agent| agent["parent"] == parent.id.as_str()) {
        Some(agent) => held::may_act(context, agent["status"].as_str().unwrap_or_default())?,
        None => false,
    };
    if !there {
        return Err(context.errored("the subordinate asked for is not there to be funded"));
    }
    let subordinate_before = api::read_budget(context, &id).await?;
    let parent_before = api::read_budget(context, &parent.id).await?;
    let body = json!({
        "action": "fundSubordinate",
        "resource": {"type": "Agent", "id": id},
        "amountMicros": FUNDING_MICROS,
    });
    let answer = held::carried(context, &fixture.instance, &parent, &body).await?;
    let done = answer.expect_done("a funding within what the parent has left was not carried out");

    let subordinate_after = api::read_budget(context, &id).await?;
    let parent_after = api::read_budget(context, &parent.id).await?;
    // A funding that was not judged and moved nothing shows nothing either way.
    if answer.unjudged() && parent_after == parent_before && subordinate_after == subordinate_before
    {
        return done;
    }
    let allowance = gained(
        context,
        subordinate_before.budget_micros,
        subordinate_after.budget_micros,
        "the subordinate's allowance did not gain what was funded",
    );
    let left = gained(
        context,
        subordinate_before.remaining_micros,
        subordinate_after.remaining_micros,
        "what the subordinate has left did not gain what was funded",
    );
    let paid = gained(
        context,
        parent_after.remaining_micros,
        parent_before.remaining_micros,
        "the parent does not have that much less left as the subordinate gained",
    );
    let kept = if parent_after.budget_micros == parent_before.budget_micros {
        Ok(())
    } else {
        Err(context.failed("funding a subordinate changed the parent's allowance"))
    };
    done.and(allowance).and(left).and(paid).and(kept)
}

under_a_lease!(c33, more_than_is_left);
under_a_lease!(c34, funding);
