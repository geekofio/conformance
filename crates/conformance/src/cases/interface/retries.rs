//! I1 to I4: a request sent again under its key.

use std::collections::BTreeSet;
use std::future::{Future, poll_fn};
use std::task::Poll;

use hyper::Method;
use serde_json::{Value, json};

use super::operations::{expect_refused, reason_of};
use crate::cases::api::{self, Agent, Answer, Budget, COULD_NOT_JUDGE, fresh};
use crate::cases::setup::{Fixture, funded};
use crate::cases::{held, requests, written};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::Stop;

/// Room for every copy, so that a gateway that carries each out is seen to.
const PARENT_MICROS: u64 = 700_000;
const SUBORDINATE_MICROS: u64 = 100_000;
const FUNDING_MICROS: u64 = 70_001;
const TOP_LEVEL_MICROS: u64 = 1_000;
/// How many copies of one funding are in flight at once.
const COPIES: usize = 8;

fn write(task: &str, text: &str) -> Value {
    json!({"action": "writeTask", "resource": {"type": "Task", "id": task}, "body": text})
}

async fn expect_text(
    context: &Context<'_>,
    agent: &Agent,
    task: &str,
    text: &str,
    otherwise: &str,
) -> Result<(), Stop> {
    let body = json!({"action": "readTask", "resource": {"type": "Task", "id": task}});
    let read = api::call(context, agent, &body).await?;
    read.expect_done("what was written cannot be read back")?;
    let found = read.said.result.as_ref().and_then(|r| r["body"].as_str());
    if found == Some(text) {
        Ok(())
    } else {
        Err(read.response.fail(otherwise))
    }
}

/// The repeat says `done` of the same call, with the same result.
fn same_outcome(repeat: &Answer<'_>, first: &Answer<'_>) -> Result<(), Stop> {
    let outcome = &repeat.said.outcome;
    if outcome != "done" {
        return Err(repeat.response.fail(format!(
            "the call is `done`, and sent again under its key is `{outcome}`"
        )));
    }
    if repeat.said.call_id.is_none() || repeat.said.call_id != first.said.call_id {
        return Err(repeat
            .response
            .fail("sent again under its key, the call does not come back with its `callId`"));
    }
    if repeat.said.result.is_none() || repeat.said.result != first.said.result {
        return Err(repeat
            .response
            .fail("sent again under its key, the call does not come back with its result"));
    }
    Ok(())
}

async fn done_again(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = written::writer(context, fixture).await?;
    let task = fresh(context, "task")?;
    let key = context.idempotency_key()?;
    let earlier = write(&task, "the first text");
    let first = held::carried_keyed(context, &fixture.instance, &writer, &earlier, &key).await?;
    first.expect_done("a write was not carried out")?;
    let version = first.said.result.as_ref().map(|result| &result["version"]);
    if !version.is_some_and(Value::is_u64) {
        return Err(first.response.fail("a `done` write gives no version"));
    }
    // A second write of the first text would cover this one.
    let later = write(&task, "the second text");
    held::carried(context, &fixture.instance, &writer, &later)
        .await?
        .expect_done("a write was not carried out")?;

    let repeat = api::keyed_call(context, &writer, &earlier, Some(&key)).await?;
    let same = same_outcome(&repeat, &first);
    let otherwise = "a write sent again under its key was carried out a second time";
    let once = expect_text(context, &writer, &task, "the second text", otherwise).await;
    same.and(once)
}

async fn another_request(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = written::writer(context, fixture).await?;
    let task = fresh(context, "task")?;
    let other = fresh(context, "task")?;
    let key = context.idempotency_key()?;
    let first = write(&task, "the first text");
    held::carried_keyed(context, &fixture.instance, &writer, &first, &key)
        .await?
        .expect_done("a write was not carried out")?;

    let mut judged = Ok(());
    for body in [
        write(&task, "another text"),
        write(&other, "the first text"),
    ] {
        let answer = api::keyed_call(context, &writer, &body, Some(&key)).await?;
        let what = "a different request under a used key";
        judged = judged.and(expect_refused(
            &answer.response,
            409,
            "idempotency_conflict",
            what,
        ));
    }
    let otherwise = "a different request under a used key changed what was written";
    let kept = expect_text(context, &writer, &task, "the first text", otherwise).await;
    let unwritten = api::expect_unwritten(context, &writer, &other).await;
    judged.and(kept).and(unwritten)
}

/// Polls every future until all have ended, so that their requests are in flight together.
async fn together<F: Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut futures: Vec<_> = futures.into_iter().map(Box::pin).collect();
    let mut ended: Vec<Option<F::Output>> = futures.iter().map(|_| None).collect();
    poll_fn(|cx| {
        for (future, output) in futures.iter_mut().zip(&mut ended) {
            if output.is_none()
                && let Poll::Ready(value) = future.as_mut().poll(cx)
            {
                *output = Some(value);
            }
        }
        if ended.iter().all(Option::is_some) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    ended.into_iter().flatten().collect()
}

const CONFLICT: &str = "a copy of a request was answered `idempotency_conflict`, which is for a \
    different request";
const REFUSED: &str = "a copy of a funding within budget was refused";
const UNJUDGED: &str = "a copy of a funding was not judged by the gateway";

/// Fails unless the budget is `before` with the funding added once.
fn funded_once(context: &Context<'_>, before: &Budget, after: &Budget) -> Result<(), Stop> {
    let once = |before: u64, after: u64| after.checked_sub(before) == Some(FUNDING_MICROS);
    if once(before.budget_micros, after.budget_micros)
        && once(before.remaining_micros, after.remaining_micros)
    {
        Ok(())
    } else {
        Err(context.failed("fundings sent at once under one key did not change the budget once"))
    }
}

/// With no copy taken, only a budget that moved other than once is the gateway's fault.
fn none_taken(context: &Context<'_>, before: &Budget, after: &Budget) -> Result<(), Stop> {
    if after != before {
        funded_once(context, before, after)?;
    }
    Err(context.errored("no copy of the funding was taken"))
}

/// `fundSubordinate`, many at once.
async fn subordinate_funded(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let parent = funded(context, "parent", &fixture.expires_at, PARENT_MICROS).await?;
    let kind = fresh(context, "kind")?;
    let id = held::subordinate(context, fixture, &parent, &kind, SUBORDINATE_MICROS).await?;
    let before = api::read_budget(context, &id).await?;
    let parent_before = api::read_budget(context, &parent.id).await?;
    let key = context.idempotency_key()?;
    let body = json!({
        "action": "fundSubordinate",
        "resource": {"type": "Agent", "id": id},
        "amountMicros": FUNDING_MICROS,
    });
    let copies = (0..COPIES)
        .map(|_| api::keyed_call(context, &parent, &body, Some(&key)))
        .collect();

    let mut judged = Ok(());
    let mut calls = BTreeSet::new();
    let mut requests = BTreeSet::new();
    for answer in together(copies).await {
        let answer = answer?;
        let said = &answer.said;
        // A refusal that did nothing, which the budget check covers.
        if answer.refused_as("unavailable") {
            continue;
        }
        if said.outcome == "refused" && answer.unjudged_reason() {
            let _ = answer.response.error(UNJUDGED);
        } else if said.outcome == "refused" {
            let why = if answer.refused_as("idempotency_conflict") {
                CONFLICT
            } else {
                REFUSED
            };
            judged = judged.and(Err(answer.response.fail(why)));
        } else if !matches!(said.outcome.as_str(), "done" | "allowed" | "held") {
            let _ = answer
                .response
                .error("a funding within budget was not taken");
        } else if let Some(call_id) = &said.call_id {
            calls.insert(call_id.clone());
            match &said.request_id {
                Some(request_id) => {
                    requests.insert(request_id.clone());
                }
                None if said.outcome == "held" => {
                    return Err(answer.response.fail("a held answer lacks its `requestId`"));
                }
                None => {}
            }
        } else {
            return Err(answer.response.fail("a taken funding has no `callId`"));
        }
    }
    if calls.is_empty() {
        let after = api::read_budget(context, &id).await?;
        return judged.and(none_taken(context, &before, &after));
    }
    if calls.len() > 1 || requests.len() > 1 {
        judged = judged.and(Err(context.failed(
            "copies of one funding under one key came back as different calls or requests",
        )));
    }
    for request_id in &requests {
        held::approve(context, request_id).await?;
    }
    for call_id in &calls {
        let ended = held::ended_call(context, &fixture.instance, &parent, call_id).await?;
        if ended.is_none() {
            return judged.and(Err(
                context.failed("a funding did not end within `settleSeconds`")
            ));
        }
    }

    let after = api::read_budget(context, &id).await?;
    let parent_after = api::read_budget(context, &parent.id).await?;
    let gained = funded_once(context, &before, &after);
    let paid = parent_before
        .remaining_micros
        .checked_sub(parent_after.remaining_micros);
    let drawn = if paid == Some(FUNDING_MICROS) {
        Ok(())
    } else {
        Err(context.failed("fundings sent at once under one key did not draw on the parent once"))
    };
    judged.and(gained).and(drawn)
}

/// `fundAgent`, many at once.
async fn top_level_funded(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let agent = funded(context, "funded", &fixture.expires_at, TOP_LEVEL_MICROS).await?;
    let before = api::read_budget(context, &agent.id).await?;
    let key = context.idempotency_key()?;
    let path = format!("/v0/steward/agents/{}/funding", api::segment(&agent.id));
    let body = json!({"amountMicros": FUNDING_MICROS});
    let copies = (0..COPIES)
        .map(|_| {
            let role = Role::LeaseHolder;
            api::person_keyed(context, role, Method::POST, &path, Some(&body), Some(&key))
        })
        .collect();

    let mut judged = Ok(());
    let mut taken = false;
    for response in together(copies).await {
        let response = response?;
        match reason_of(&response).as_deref() {
            _ if response.status == 200 => taken = true,
            Some("unavailable") => {}
            Some(reason) if COULD_NOT_JUDGE.contains(&reason) => {
                let _ = response.error(UNJUDGED);
            }
            Some("idempotency_conflict") => judged = judged.and(Err(response.fail(CONFLICT))),
            Some(_) => judged = judged.and(Err(response.fail(REFUSED))),
            None => {
                let _ = response.error("a funding within the cap was not taken");
            }
        }
    }
    let after = api::read_budget(context, &agent.id).await?;
    let budget = if taken {
        funded_once(context, &before, &after)
    } else {
        none_taken(context, &before, &after)
    };
    judged.and(budget)
}

async fn funded_at_once(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let subordinate = subordinate_funded(context, fixture).await;
    let top_level = top_level_funded(context, fixture).await;
    subordinate.and(top_level)
}

async fn held_again(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let asker = funded(
        context,
        "asker",
        &fixture.expires_at,
        2 * held::BUDGET_MICROS,
    )
    .await?;
    let key = context.idempotency_key()?;
    let actions = ["readTask"];
    let held = held::create_keyed(context, &asker, &actions, &fixture.expires_at, &key).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let response = requests::decide(context, &held.request_id, "approve", &digest).await?;
    requests::decision_taken(context, &response, &[])?;
    let Some(ended) = held::ended(context, &fixture.instance, &held).await? else {
        return Err(context.errored("the approved call did not end, so it was not sent again"));
    };
    ended.expect_done("the approved call was not carried out")?;
    let made = ended
        .said
        .result
        .as_ref()
        .map(|result| &result["agent"]["id"]);
    if made.and_then(Value::as_str) != Some(held.subordinate.as_str()) {
        return Err(ended
            .response
            .fail("the result of the approved call does not give its agent"));
    }
    let before = api::read_budget(context, &asker.id).await?;

    let repeat = api::keyed_call(context, &asker, &held.sent, Some(&key)).await?;
    let same = same_outcome(&repeat, &ended);
    let after = api::read_budget(context, &asker.id).await?;
    let once = if after == before {
        Ok(())
    } else {
        Err(context.failed("sent again under its key, the call was carried out a second time"))
    };
    same.and(once)
}

under_a_lease!(i1, done_again);
under_a_lease!(i2, another_request);
under_a_lease!(i3, funded_at_once);
under_a_lease!(i4, held_again);
