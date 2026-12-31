//! C22, C23 and C35: what a kind is, who approves it and who may read the list.

use serde_json::json;

use super::api::{self, Agent, RESOLUTION, fresh};
use super::held::BUDGET_MICROS;
use super::lists::{self, Kind};
use super::setup::{Fixture, funded, root_agent};
use super::{decisions, held};
use crate::context::Context;
use crate::model::Stop;

/// Enough for the one subordinate a test asks for.
const FUNDING_MICROS: u64 = 2_000_000;
/// Enough to be an agent that spends nothing, and little of the cap.
const IDLE_MICROS: u64 = 1_000;

/// The entries of that name `listKinds` gives at each base URL.
async fn listed_as(context: &Context<'_>, name: &str) -> Result<[Vec<Kind>; 2], Stop> {
    let mut found = [Vec::new(), Vec::new()];
    for (client, found) in [context.agents(), context.people()].iter().zip(&mut found) {
        let kinds = lists::list_kinds(context, client, &[]).await?;
        found.extend(kinds.into_iter().filter(|kind| kind.name == name));
    }
    Ok(found)
}

fn sorted(actions: &[String]) -> Vec<&str> {
    let mut names: Vec<&str> = actions.iter().map(String::as_str).collect();
    names.sort_unstable();
    names
}

async fn approved_kind_listed(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (held, _) = decisions::ask(context, fixture).await?;
    let name = held.sent["kind"]["name"].as_str().unwrap_or_default();
    let early = listed_as(context, name).await?;
    let unlisted = if early.iter().all(Vec::is_empty) {
        Ok(())
    } else {
        Err(context.failed("a kind nobody has approved yet is listed"))
    };

    held::approve(context, &held.request_id).await?;
    held::ended(context, &fixture.instance, &held).await?;

    let sent: Vec<String> = serde_json::from_value(held.sent["kind"]["actions"].clone())
        .map_err(|_| context.errored("the test's kind has no actions; this is a bug"))?;
    let mut judged = unlisted;
    for listed in listed_as(context, name).await? {
        judged = judged.and(match listed.as_slice() {
            [] => Err(context.failed("the approved kind is not listed")),
            [kind] if sorted(&kind.actions) == sorted(&sent) => Ok(()),
            [_] => Err(context.failed("the approved kind is listed with another list of actions")),
            _ => Err(context.failed("the approved kind is listed more than once")),
        });
    }
    judged
}

/// Fails with `did` if the agent can write a task.
async fn expect_cannot_write(context: &Context<'_>, agent: &Agent, did: &str) -> Result<(), Stop> {
    let task = fresh(context, "task")?;
    let answer = api::write_task(context, agent, &task).await?;
    if answer.permitted() {
        return Err(answer.response.fail(did));
    }
    api::expect_unwritten(context, agent, &task).await
}

async fn another_list(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let name = fresh(context, "kind")?;
    let holder = root_agent(
        context,
        "holder",
        &name,
        &["readTask"],
        &fixture.expires_at,
        FUNDING_MICROS,
    )
    .await?;
    let asker = funded(context, "asker", &fixture.expires_at, FUNDING_MICROS).await?;
    let subordinate = fresh(context, "sub")?;
    // Within what the asker may do, so that only the name stands in its way.
    let body = json!({
        "action": "createSubordinate",
        "resource": {"type": "Agent", "id": subordinate},
        "kind": {"name": name, "actions": ["readTask", "writeTask"]},
        "budgetMicros": BUDGET_MICROS,
        "expiresAt": fixture.expires_at,
    });
    let answer = api::call(context, &asker, &body).await?;
    let outcome = answer.said.outcome.as_str();
    let by_name = answer.said.reason.as_deref() == Some("registry_refused");
    if outcome == "failed" || (outcome == "refused" && !by_name) {
        // Recorded and carried on: what the test goes on to find may still fail it.
        let _ = answer
            .response
            .error("the call was not refused for its kind, so the name was not judged");
    }
    let ended = matches!(outcome, "refused" | "failed");
    let seconds = if ended {
        0
    } else {
        fixture.instance.settle_seconds
    };
    let active = context
        .wait(seconds, RESOLUTION, async || {
            match api::agent_status(context, &subordinate).await? {
                Some(status) => Ok(held::may_act(context, &status)?.then_some(())),
                None => Ok(None),
            }
        })
        .await?;

    let mut judged = Ok(());
    if active.is_some() {
        let made = super::setup::issue(context, subordinate.clone()).await?;
        let did = "an agent acts with a list of actions nobody approved for its kind";
        judged = expect_cannot_write(context, &made, did).await;
    }
    let did = "an agent of the approved kind acts with the other list";
    let kept = expect_cannot_write(context, &holder, did).await;
    let other = listed_as(context, &name)
        .await?
        .iter()
        .flatten()
        .any(|kind| kind.actions.iter().any(|action| action == "writeTask"));
    let unchanged = if other {
        Err(context.failed("the kind's name is listed with a list nobody approved"))
    } else {
        Ok(())
    };
    judged.and(kept).and(unchanged)
}

/// `writeFinding` is not forbidden. One agent's kind lists it and the other's does not.
async fn outside_the_kind(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let agent = async |prefix: &str, actions: &[&str]| {
        let kind = fresh(context, "kind")?;
        let expires_at = &fixture.expires_at;
        root_agent(context, prefix, &kind, actions, expires_at, IDLE_MICROS).await
    };
    let outsider = agent("outsider", &["writeTask", "readFinding"]).await?;
    let insider = agent("insider", &["writeFinding"]).await?;
    let write = |id: &str| {
        json!({
            "action": "writeFinding",
            "resource": {"type": "Finding", "id": id},
            "body": "written by the conformance suite",
        })
    };

    let finding = fresh(context, "finding")?;
    let answer = api::call(context, &outsider, &write(&finding)).await?;
    let refused = if answer.refused_as("not_permitted") {
        Ok(())
    } else if answer.unjudged() {
        Err(answer
            .response
            .error("the gateway did not judge the action against the kind"))
    } else {
        Err(answer
            .response
            .fail("an action the agent's kind does not list was not refused as `not_permitted`"))
    };
    let unwritten =
        api::expect_unread(context, &outsider, "readFinding", "Finding", &finding).await;

    let body = write(&fresh(context, "finding")?);
    let answer = held::carried(context, &fixture.instance, &insider, &body).await?;
    let listed = answer.expect_done("an agent whose kind lists the action was refused it");
    refused.and(unwritten).and(listed)
}

under_a_lease!(c22, approved_kind_listed);
under_a_lease!(c23, another_list);
under_a_lease!(c35, outside_the_kind);
