//! I14 to I17: a stop's note and what the log gives back.

use hyper::Method;
use serde_json::{Value, json};

use super::operations::expect_refused;
use crate::cases::api::{self, Agent, Answer, fresh, person};
use crate::cases::setup::{Fixture, funded};
use crate::cases::{audit, held, kept, requests, written};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::Stop;

const NOTE_CHARS: usize = 10_000;

fn write(context: &Context<'_>) -> Result<Value, Stop> {
    let task = fresh(context, "task")?;
    Ok(json!({
        "action": "writeTask",
        "resource": {"type": "Task", "id": task},
        "body": "written by the conformance suite",
    }))
}

async fn long_note(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = written::writer(context, fixture).await?;
    let body = json!({"note": "n".repeat(NOTE_CHARS)});
    let role = Role::LeaseHolder;
    let path = "/v0/steward/stop";
    let response = person(context, role, Method::POST, path, Some(&body)).await?;
    let taken = response.expect_listed(200);
    let stopped = if api::read_lease(context).await?.state == "stopped" {
        Ok(())
    } else {
        Err(context.failed("after a stop with a long note, the lease does not read `stopped`"))
    };
    let answer = api::call(context, &writer, &write(context)?).await?;
    let what = "a call after a stop with a long note";
    taken
        .and(stopped)
        .and(expect_refused(&answer.response, 403, "stopped", what))
}

/// A call that was carried out, so that the log has entries in a row.
async fn written_once(context: &Context<'_>, fixture: &Fixture) -> Result<Agent, Stop> {
    let writer = written::writer(context, fixture).await?;
    let body = write(context)?;
    held::carried(context, &fixture.instance, &writer, &body)
        .await?
        .expect_done("a write was not carried out")?;
    Ok(writer)
}

fn is_sha256(value: &Value) -> bool {
    let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
    value
        .as_str()
        .is_some_and(|text| text.len() == 64 && text.bytes().all(hex))
}

async fn chained(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    written_once(context, fixture).await?;
    let entries = audit::entries(context, |_| {}).await?;
    if entries.len() < 2 {
        return Err(context.failed("after several acts, the log does not list two entries"));
    }
    let chained = entries
        .windows(2)
        .all(|pair| is_sha256(&pair[0]["hash"]) && pair[1]["previousHash"] == pair[0]["hash"]);
    if chained {
        Ok(())
    } else {
        Err(context.failed("an entry's `previousHash` is not the `hash` of the one before"))
    }
}

async fn changed_head(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    written_once(context, fixture).await?;
    let head = audit::read_head(context).await?;
    let response = audit::verify(context, &kept::changed(&head)).await?;
    let what = "verifying from a head with one character changed";
    expect_refused(&response, 409, "log_mismatch", what)
}

fn call_id(answer: &Answer<'_>) -> Result<String, Stop> {
    let missing = || {
        answer
            .response
            .fail("an answer to a call lacks its `callId`")
    };
    answer.said.call_id.clone().ok_or_else(missing)
}

async fn listed_by_call(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = written::writer(context, fixture).await?;
    let done = held::carried(context, &fixture.instance, &writer, &write(context)?).await?;
    done.expect_done("a write was not carried out")?;
    let body = json!({
        "action": "modifyRules",
        "resource": {"type": "Rules", "id": fresh(context, "resource")?},
    });
    let refused = api::call(context, &writer, &body).await?;
    if refused.said.outcome != "refused" {
        return Err(refused
            .response
            .error("a forbidden call was not refused, so it is not known how it ended"));
    }
    let asker = funded(
        context,
        "asker",
        &fixture.expires_at,
        2 * held::BUDGET_MICROS,
    )
    .await?;
    let held = held::create(context, &asker, &["readTask"], &fixture.expires_at).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let response = requests::decide(context, &held.request_id, "approve", &digest).await?;
    requests::decision_taken(context, &response, &[])?;
    let Some(approved) = held::ended(context, &fixture.instance, &held).await? else {
        return Err(context.errored("the approved call did not end"));
    };
    approved.expect_done("the approved call was not carried out")?;

    let mut calls = vec![(call_id(&done)?, "done"), (held.call_id.clone(), "done")];
    // A refusal may come with no `callId`, and then there is nothing to list it by.
    if let Some(id) = &refused.said.call_id {
        calls.push((id.clone(), "deny"));
    }
    let mut judged = Ok(());
    for (id, decision) in calls {
        let entries = audit::entries_of(context, &id).await?;
        if entries.iter().any(|entry| entry["callId"] != id.as_str()) {
            judged = judged.and(Err(
                context.failed("an entry listed by a call id does not hold that call id")
            ));
        }
        // A person's decision is no word on what became of the call.
        let says = |entry: &Value| {
            entry["decision"] == decision
                && entry["action"].is_string()
                && entry.get("operatorAct").is_none()
        };
        if !entries.iter().any(says) {
            judged = judged.and(Err(context.failed(format!(
                "no entry listed by a call id says `{decision}`, which the call came to"
            ))));
        }
    }
    judged
}

under_a_lease!(i14, long_note);
under_a_lease!(i15, chained);
under_a_lease!(i16, changed_head);
under_a_lease!(i17, listed_by_call);
