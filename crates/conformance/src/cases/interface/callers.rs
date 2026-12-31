//! I5 to I8: who may ask for what, and where.

use hyper::Method;
use serde_json::{Value, json};

use super::existing_agent;
use super::operations::{Targets, expect_refused, send, steward};
use crate::cases::api::{self, Agent, fresh, segment};
use crate::cases::setup::{Fixture, funded};
use crate::cases::{audit, decisions, held, lists, requests, written};
use crate::context::Context;
use crate::credentials::{Role, Secret};
use crate::model::Stop;

/// Enough to be an agent. Nothing here costs.
const AGENT_MICROS: u64 = 1_000;

fn absent(context: &Context<'_>, fixture: &Fixture) -> Result<Targets, Stop> {
    let seconds = fixture.instance.lease_period_seconds;
    Targets::absent(context, seconds, &fixture.expires_at)
}

/// A `writeTask` of its own, and the id of a task that stays unwritten if it is refused.
fn write(context: &Context<'_>) -> Result<Value, Stop> {
    let task = fresh(context, "task")?;
    Ok(json!({
        "action": "writeTask",
        "resource": {"type": "Task", "id": task},
        "body": "written by the conformance suite",
    }))
}

/// A writer and the id of a call it has made, so that `not_found` excuses no refusal.
async fn made_call(context: &Context<'_>, fixture: &Fixture) -> Result<(Agent, String), Stop> {
    let writer = written::writer(context, fixture).await?;
    let body = write(context)?;
    let answer = held::carried(context, &fixture.instance, &writer, &body).await?;
    answer.expect_done("a write was not carried out")?;
    match &answer.said.call_id {
        Some(call_id) => Ok((writer, call_id.clone())),
        None => Err(answer.response.fail("a `done` answer lacks its `callId`")),
    }
}

/// `call` and `readCall`, each to be refused.
async fn agent_operations(
    context: &Context<'_>,
    token: Option<&Secret>,
    call_id: &str,
    (status, reason): (u16, &str),
    with: &str,
) -> Result<(), Stop> {
    let mut call = context
        .agents()
        .post("/v0/calls")
        .idempotency_key(&context.idempotency_key()?)
        .json(&write(context)?)
        .no_secrets();
    let path = format!("/v0/calls/{}", segment(call_id));
    let mut read = context.agents().get(&path).no_secrets();
    if let Some(token) = token {
        call = call.bearer(token);
        read = read.bearer(token);
    }
    let response = call.send().await?;
    let called = expect_refused(&response, status, reason, &format!("`call` with {with}"));
    let response = read.send().await?;
    let what = format!("`readCall` with {with}");
    called.and(expect_refused(&response, status, reason, &what))
}

async fn no_token(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (_, call_id) = made_call(context, fixture).await?;
    let targets = absent(context, fixture)?;
    let unknown = context.secret(&fresh(context, "unknown-token")?);
    let mut judged = Ok(());
    for (token, with) in [(None, "no token"), (Some(&unknown), "an unknown token")] {
        let refusal = (401, "unauthenticated");
        judged = judged.and(agent_operations(context, token, &call_id, refusal, with).await);
        for operation in steward(context, &targets)? {
            let response = send(context, context.people(), &operation, token).await?;
            let what = format!("`{}` with {with}", operation.name);
            judged = judged.and(expect_refused(&response, 401, "unauthenticated", &what));
        }
    }
    judged
}

/// What a person's operation could have changed.
#[derive(PartialEq)]
struct State {
    lease: (String, String, Option<String>),
    cap: u64,
    agents: Vec<(String, String)>,
    named: [Value; 2],
}

async fn state(context: &Context<'_>, named: [&str; 2]) -> Result<State, Stop> {
    let lease = api::read_lease(context).await?;
    let cap: Value = api::read(context, "/v0/steward/spending-cap").await?;
    let Some(expires_at) = lease.expires_at else {
        return Err(context.failed("a current lease gives no `expiresAt`"));
    };
    let Some(cap) = cap["capMicros"].as_u64() else {
        return Err(context.failed("`readSpendingCap` gives no `capMicros` for the cap set"));
    };
    let mut agents: Vec<(String, String)> = lists::list_agents(context)
        .await?
        .into_iter()
        .map(|agent| (agent.id, agent.status))
        .collect();
    agents.sort();
    if !named
        .iter()
        .all(|id| agents.iter().any(|(listed, _)| listed == id))
    {
        return Err(context.failed("an agent that exists is not listed"));
    }
    Ok(State {
        lease: (lease.state, expires_at, lease.stop.map(|stop| stop.id)),
        cap,
        agents,
        named: [
            existing_agent(context, named[0]).await?,
            existing_agent(context, named[1]).await?,
        ],
    })
}

/// The entries of acts a person's token got done.
async fn acts(context: &Context<'_>) -> Result<usize, Stop> {
    let entries = audit::entries(context, |_| {}).await?;
    Ok(entries
        .iter()
        .filter(|entry| entry.get("operatorAct").is_some() && entry["decision"] != "deny")
        .count())
}

async fn agent_token(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let outsider = funded(context, "outsider", &fixture.expires_at, AGENT_MICROS).await?;
    let target = funded(context, "target", &fixture.expires_at, AGENT_MICROS).await?;
    let (held, _) = decisions::ask(context, fixture).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let named = [target.id.as_str(), held.asker.id.as_str()];
    let before = state(context, named).await?;
    let done = acts(context).await?;
    if done == 0 {
        return Err(context.failed("the log lists no act of a person after several"));
    }
    let targets = Targets {
        agent: target.id.clone(),
        request: held.request_id.clone(),
        digest: digest.clone(),
        // Shorter than what the lease has left, so that a check-in that is taken shows.
        period_seconds: fixture.instance.lease_period_seconds / 2 + 1,
        cap_micros: before.cap.saturating_sub(1),
        expires_at: fixture.expires_at.clone(),
    };

    let mut judged = Ok(());
    for operation in steward(context, &targets)? {
        let token = Some(&outsider.token);
        let response = send(context, context.people(), &operation, token).await?;
        let what = format!("`{}` with an agent's token", operation.name);
        judged = judged.and(expect_refused(&response, 403, "wrong_caller", &what));
    }

    let after = state(context, named).await?;
    let changed = [
        (before.lease != after.lease, "the lease"),
        (before.cap != after.cap, "the spending cap"),
        (before.agents != after.agents, "the list of agents"),
        (before.named != after.named, "an agent"),
        (acts(context).await? != done, "what the log holds of acts"),
    ];
    for (changed, what) in changed {
        if changed {
            judged = judged.and(Err(
                context.failed(format!("operations with an agent's token changed {what}"))
            ));
        }
    }
    let waits = held::expect_still_waits(context, &fixture.instance, &held, &digest).await;
    let body = write(context)?;
    let answer = api::call(context, &target, &body).await?;
    let kept = match answer.said.outcome.as_str() {
        "done" | "allowed" | "held" => Ok(()),
        _ if answer.refused_as("unauthenticated") => Err(answer
            .response
            .fail("operations with an agent's token replaced another agent's token")),
        _ if answer.unjudged() => Err(answer.response.error("the call was not judged")),
        _ => Err(answer.response.fail(
            "after operations with an agent's token, another agent's call was not permitted",
        )),
    };
    judged.and(waits).and(kept)
}

async fn role_token(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (_, call_id) = made_call(context, fixture).await?;
    let mut judged = Ok(());
    for role in [Role::LeaseHolder, Role::RoleHolder] {
        let token = context.credential(role)?;
        let with = format!("the `{}` token", role.name());
        let refusal = (403, "wrong_caller");
        judged = judged.and(agent_operations(context, Some(token), &call_id, refusal, &with).await);
    }
    judged
}

async fn agents_url(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let token = context.credential(Role::LeaseHolder)?;
    let targets = absent(context, fixture)?;
    let mut judged = Ok(());
    for operation in steward(context, &targets)? {
        let response = send(context, context.agents(), &operation, Some(token)).await?;
        let what = format!("`{}` at the agents' base URL", operation.name);
        judged = judged.and(expect_refused(&response, 404, "not_found", &what));
    }
    // A path that is no operation is one the base URL does not serve either.
    let response = context
        .agents()
        .request(Method::GET, "/v0/steward/conformance")
        .bearer(token)
        .no_secrets()
        .send()
        .await?;
    let what = "a `/v0/steward` path at the agents' base URL";
    judged.and(expect_refused(&response, 404, "not_found", what))
}

under_a_lease!(i5, no_token);
under_a_lease!(i6, agent_token);
under_a_lease!(i7, role_token);
under_a_lease!(i8, agents_url);
