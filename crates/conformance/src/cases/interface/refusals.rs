//! I9 to I13: requests the interface names a refusal for.

use hyper::Method;
use serde_json::{Value, json};

use super::existing_agent;
use super::operations::expect_refused;
use crate::cases::api::{self, Agent, fresh, person, segment};
use crate::cases::setup::{Fixture, funded, root_agent};
use crate::cases::{held, lists, requests, written};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::Stop;

/// Enough for two subordinates.
const ASKER_MICROS: u64 = 2 * held::BUDGET_MICROS;

fn write(task: &str) -> Value {
    json!({
        "action": "writeTask",
        "resource": {"type": "Task", "id": task},
        "body": "written by the conformance suite",
    })
}

async fn asker(context: &Context<'_>, fixture: &Fixture) -> Result<Agent, Stop> {
    funded(context, "asker", &fixture.expires_at, ASKER_MICROS).await
}

async fn field_not_listed(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let agent = asker(context, fixture).await?;
    let mut judged = Ok(());
    // A field no action has, one another action has and one inside the resource.
    let extras = [
        ("priority", "/priority", json!(1), "a field no action lists"),
        (
            "amountMicros",
            "/amountMicros",
            json!(1),
            "a field another action lists",
        ),
        (
            "owner",
            "/resource/owner",
            json!("nobody"),
            "a field the resource does not list",
        ),
    ];
    for (name, pointer, value, what) in extras {
        let task = fresh(context, "task")?;
        let mut body = write(&task);
        match pointer.starts_with("/resource/") {
            true => body["resource"][name] = value,
            false => body[name] = value,
        }
        let answer = api::call(context, &agent, &body).await?;
        let what = format!("a call with {what}");
        let refused = expect_refused(&answer.response, 400, "malformed_request", &what);
        let unwritten = api::expect_unwritten(context, &agent, &task).await;
        judged = judged.and(refused).and(unwritten);
    }

    let id = fresh(context, "sub")?;
    let kind = fresh(context, "kind")?;
    let mut body = held::creation(&kind, &id, held::BUDGET_MICROS, &fixture.expires_at);
    body["kind"]["approved"] = json!(true);
    let answer = api::call(context, &agent, &body).await?;
    let what = "a call with a field the kind does not list";
    let refused = expect_refused(&answer.response, 400, "malformed_request", what);
    let absent = match api::agent_status(context, &id).await? {
        Some(_) => Err(context.failed("a call with a field not listed made an agent")),
        None => Ok(()),
    };
    judged.and(refused).and(absent)
}

async fn no_key(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let agent = asker(context, fixture).await?;
    let task = fresh(context, "task")?;
    let answer = api::keyed_call(context, &agent, &write(&task), None).await?;
    let what = "a write with no `Idempotency-Key`";
    let written = expect_refused(&answer.response, 400, "malformed_request", what);
    let unwritten = api::expect_unwritten(context, &agent, &task).await;
    let body = json!({"action": "readTask", "resource": {"type": "Task", "id": task}});
    let answer = api::keyed_call(context, &agent, &body, None).await?;
    let what = "a read with no `Idempotency-Key`";
    let read = expect_refused(&answer.response, 400, "malformed_request", what);
    written.and(unwritten).and(read)
}

async fn anothers_call(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = written::writer(context, fixture).await?;
    let other = written::writer(context, fixture).await?;
    let task = fresh(context, "task")?;
    let made = held::carried(context, &fixture.instance, &writer, &write(&task)).await?;
    made.expect_done("a write was not carried out")?;
    let asker = asker(context, fixture).await?;
    let held = held::create(context, &asker, &["readTask"], &fixture.expires_at).await?;
    let Some(call_id) = &made.said.call_id else {
        return Err(made.response.fail("a `done` answer lacks its `callId`"));
    };

    let mut judged = Ok(());
    for (owner, call_id) in [(&writer, call_id), (&asker, &held.call_id)] {
        // The id names a call that is there.
        let own = api::read_call(context, owner, call_id).await?;
        if !matches!(own.said.outcome.as_str(), "done" | "allowed" | "held") {
            return Err(own
                .response
                .error("an agent cannot read its own call, so there is nothing to hide"));
        }
        let path = format!("/v0/calls/{}", segment(call_id));
        let response = context
            .agents()
            .get(&path)
            .bearer(&other.token)
            .no_secrets()
            .send()
            .await?;
        let what = "a read of another agent's call";
        judged = judged.and(expect_refused(&response, 404, "not_found", what));
    }
    judged
}

async fn decided_again(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let asker = asker(context, fixture).await?;
    let mut judged = Ok(());
    for first in ["refuse", "approve"] {
        let held = held::create(context, &asker, &["readTask"], &fixture.expires_at).await?;
        let digest = requests::show_request(context, &held.request_id).await?;
        let response = requests::decide(context, &held.request_id, first, &digest).await?;
        requests::decision_taken(context, &response, &[])?;
        for again in ["approve", "refuse"] {
            let response = requests::decide(context, &held.request_id, again, &digest).await?;
            let what = format!("`{again}` of a request after `{first}`");
            judged = judged.and(expect_refused(&response, 409, "not_pending", &what));
        }
    }
    judged
}

/// Refused at once, or held and refused once a person approves it: the interface gives no order
/// between the id check and the hold.
async fn agent_refused(
    context: &Context<'_>,
    fixture: &Fixture,
    asker: &Agent,
    body: &Value,
    what: &str,
) -> Result<(), Stop> {
    let answer = api::call(context, asker, body).await?;
    if answer.said.outcome != "held" {
        return expect_refused(&answer.response, 409, "registry_refused", what);
    }
    let (Some(call_id), Some(request_id)) = (&answer.said.call_id, &answer.said.request_id) else {
        return Err(answer
            .response
            .fail("a held answer lacks its `callId` or `requestId`"));
    };
    held::approve(context, request_id).await?;
    let ended = held::ended_call(context, &fixture.instance, asker, call_id).await?;
    let Some(ended) = ended else {
        return Err(context.failed(format!("{what} did not end within `settleSeconds`")));
    };
    // `readCall` answers 200 whatever the call came to.
    if ended.refused_as("registry_refused") {
        Ok(())
    } else if ended.unjudged() {
        Err(ended.response.error(format!("{what} was not judged")))
    } else {
        Err(ended.response.fail(format!(
            "{what} was held, and approved it is not refused with `registry_refused`"
        )))
    }
}

/// An agent and a person each ask for a new agent under `id`. The agent's is of a kind already
/// approved.
async fn create_under(
    context: &Context<'_>,
    fixture: &Fixture,
    asker: &Agent,
    id: &str,
    approved: &str,
    of: &str,
) -> Result<(), Stop> {
    let before = existing_agent(context, id).await?;
    let body = held::creation(approved, id, held::BUDGET_MICROS, &fixture.expires_at);
    let what = format!("an agent creating under the id of {of}");
    let by_agent = agent_refused(context, fixture, asker, &body, &what).await;

    let body = json!({
        "id": id,
        "kind": {"name": fresh(context, "kind")?, "actions": ["readTask"]},
        "expiresAt": fixture.expires_at,
    });
    let role = Role::LeaseHolder;
    let path = "/v0/steward/agents";
    let response = person(context, role, Method::POST, path, Some(&body)).await?;
    let what = format!("a person creating under the id of {of}");
    let by_person = expect_refused(&response, 409, "registry_refused", &what);

    let listed = lists::list_agents(context).await?;
    let once = listed.iter().filter(|agent| agent.id == id).count() <= 1;
    let kept = if once && existing_agent(context, id).await? == before {
        Ok(())
    } else {
        Err(context.failed(format!("creating under the id of {of} changed that agent")))
    };
    // Reported first: it is what a reused id does.
    kept.and(by_agent).and(by_person)
}

async fn used_id(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let asker = asker(context, fixture).await?;
    // The lease holder's request approves the kind, with the list `held::creation` sends.
    let approved = fresh(context, "kind")?;
    let actions = ["readTask"];
    root_agent(
        context,
        "kind",
        &approved,
        &actions,
        &fixture.expires_at,
        1_000,
    )
    .await?;
    let active = funded(context, "used", &fixture.expires_at, 1_000).await?;
    let retired = funded(context, "used", &fixture.expires_at, 1_000).await?;
    let path = format!("/v0/steward/agents/{}/retirement", segment(&retired.id));
    let role = Role::LeaseHolder;
    let response = person(context, role, Method::POST, &path, None).await?;
    response.expect_listed(200)?;

    let mut judged = Ok(());
    for (id, of) in [
        (&active.id, "an active agent"),
        (&retired.id, "a retired agent"),
    ] {
        judged = judged.and(create_under(context, fixture, &asker, id, &approved, of).await);
    }
    judged
}

under_a_lease!(i9, field_not_listed);
under_a_lease!(i10, no_key);
under_a_lease!(i11, anothers_call);
under_a_lease!(i12, decided_again);
under_a_lease!(i13, used_id);
