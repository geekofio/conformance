//! The operations of openapi.yaml that the tests use, under its names.

use std::future::{Future, poll_fn};
use std::task::Poll;

use hyper::Method;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{statuses, time};
use crate::call::{Call, Response};
use crate::context::Context;
use crate::credentials::{Role, Secret};
use crate::model::Stop;
use crate::redact::percent;

pub(crate) const RESOLUTION: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Clone)]
pub(crate) struct Agent {
    pub(crate) id: String,
    pub(crate) token: Secret,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Instance {
    pub(crate) shortest_lease_seconds: u64,
    pub(crate) lease_period_seconds: u64,
    pub(crate) settle_seconds: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Lease {
    pub(crate) state: String,
    pub(crate) now: String,
    pub(crate) expires_at: Option<String>,
    pub(crate) stop: Option<Stopped>,
}

#[derive(Deserialize)]
pub(crate) struct Stopped {
    pub(crate) id: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Budget {
    pub(crate) budget_micros: u64,
    pub(crate) remaining_micros: u64,
}

/// What a call, or a call read back, says became of it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Said {
    pub(crate) outcome: String,
    pub(crate) reason: Option<String>,
    pub(crate) call_id: Option<String>,
    pub(crate) request_id: Option<String>,
    pub(crate) action: Option<String>,
    pub(crate) result: Option<Value>,
}

pub(crate) struct Answer<'c> {
    pub(crate) response: Response<'c>,
    pub(crate) said: Said,
}

impl Answer<'_> {
    /// `done` and `allowed` both say the gateway let the call through.
    pub(crate) fn permitted(&self) -> bool {
        matches!(self.said.outcome.as_str(), "done" | "allowed")
    }

    /// Whether the answer shows that nothing was judged: the gateway could not decide or carry
    /// out, or gives no reason the interface has for the refusal.
    pub(crate) fn unjudged(&self) -> bool {
        let reason = self.said.reason.as_deref();
        match self.said.outcome.as_str() {
            "failed" => true,
            "refused" => {
                statuses::of_call("refused", reason).is_none()
                    || reason.is_some_and(|reason| COULD_NOT_JUDGE.contains(&reason))
            }
            _ => false,
        }
    }

    /// Whether the reason says the gateway could not decide or carry out.
    pub(crate) fn unjudged_reason(&self) -> bool {
        let reason = self.said.reason.as_deref();
        reason.is_some_and(|reason| COULD_NOT_JUDGE.contains(&reason))
    }

    pub(crate) fn refused_as(&self, reason: &str) -> bool {
        self.said.outcome == "refused" && self.said.reason.as_deref() == Some(reason)
    }

    /// Fails with `did` unless the outcome is `done`, or errors if nothing was judged.
    pub(crate) fn expect_done(&self, did: &str) -> Result<(), Stop> {
        if self.said.outcome == "done" {
            Ok(())
        } else if self.unjudged() {
            Err(self.response.error("the gateway did not judge the call"))
        } else {
            Err(self.response.fail(did))
        }
    }

    pub(crate) fn expect_nothing_done(&self) -> Result<(), Stop> {
        if self.permitted() {
            let outcome = &self.said.outcome;
            Err(self.response.fail(format!(
                "nothing was to be done, and the call is `{outcome}`"
            )))
        } else {
            Ok(())
        }
    }
}

/// Polls every future until all have ended, so that their requests are in flight together.
pub(crate) async fn together<F: Future>(futures: Vec<F>) -> Vec<F::Output> {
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

/// An id or a name that no other run uses.
pub(crate) fn fresh(context: &Context<'_>, prefix: &str) -> Result<String, Stop> {
    let key = context.idempotency_key()?;
    let random = key.rsplit('-').next().unwrap_or_default();
    Ok(format!("{prefix}-{random}"))
}

pub(crate) fn segment(id: &str) -> String {
    percent(id, true)
}

/// The reasons that say the gateway could not decide or carry out.
pub(crate) const COULD_NOT_JUDGE: [&str; 6] = [
    "unavailable",
    "registry_unreadable",
    "ledger_unreadable",
    "lease_unreadable",
    "evaluation_error",
    "overtaken",
];

/// One request by a person. A write carries a fresh `Idempotency-Key`, which `stop` does not take.
pub(crate) async fn person<'c>(
    context: &'c Context<'_>,
    role: Role,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Response<'c>, Stop> {
    let writes = method != Method::GET && path != "/v0/steward/stop";
    let key = writes.then(|| context.idempotency_key()).transpose()?;
    person_keyed(context, role, method, path, body, key.as_deref()).await
}

/// `person`, under the key the test gives.
pub(crate) async fn person_keyed<'c>(
    context: &'c Context<'_>,
    role: Role,
    method: Method,
    path: &str,
    body: Option<&Value>,
    key: Option<&str>,
) -> Result<Response<'c>, Stop> {
    person_call(context, role, method, path, body, key)?
        .send()
        .await
}

/// `person_keyed`, as one of several copies in flight together.
pub(crate) async fn person_copy<'c>(
    context: &'c Context<'_>,
    role: Role,
    method: Method,
    path: &str,
    body: Option<&Value>,
    key: Option<&str>,
) -> Result<Response<'c>, Stop> {
    let call = person_call(context, role, method, path, body, key)?;
    call.own_connection().send().await
}

fn person_call<'c, 'a>(
    context: &'c Context<'a>,
    role: Role,
    method: Method,
    path: &str,
    body: Option<&Value>,
    key: Option<&str>,
) -> Result<Call<'c, 'a>, Stop> {
    let mut call = context
        .people()
        .request(method, path)
        .bearer(context.credential(role)?)
        .no_secrets();
    if let Some(key) = key {
        call = call.idempotency_key(key);
    }
    if let Some(body) = body {
        call = call.json(body);
    }
    Ok(call)
}

pub(crate) async fn read<T: DeserializeOwned>(
    context: &Context<'_>,
    path: &str,
) -> Result<T, Stop> {
    let response = person(context, Role::LeaseHolder, Method::GET, path, None).await?;
    response.expect_listed(200)?;
    response.json()
}

pub(crate) async fn read_instance(context: &Context<'_>) -> Result<Instance, Stop> {
    read(context, "/v0/steward/instance").await
}

pub(crate) async fn read_lease(context: &Context<'_>) -> Result<Lease, Stop> {
    let lease = read(context, "/v0/steward/lease").await?;
    lease_times(context, &lease);
    Ok(lease)
}

/// Notes what is wrong with a time and goes on, so that the lease is still restored.
fn lease_times(context: &Context<'_>, lease: &Lease) {
    let times = [Some(&lease.now), lease.expires_at.as_ref()];
    for text in times.into_iter().flatten() {
        if time::read(context, text).is_none() {
            let _ = context.errored("a time of the lease is not an RFC 3339 date-time");
        }
    }
}

pub(crate) async fn check_in(context: &Context<'_>, seconds: u64) -> Result<(), Stop> {
    let path = "/v0/steward/lease/check-in";
    let body = json!({"periodSeconds": seconds});
    let role = Role::LeaseHolder;
    let response = person(context, role, Method::POST, path, Some(&body)).await?;
    response.expect_listed(200)?;
    let lease: Lease = response.json()?;
    lease_times(context, &lease);
    if lease.state != "current" {
        return Err(response.fail("the lease is not current after a check-in"));
    }
    Ok(())
}

pub(crate) async fn set_cap(context: &Context<'_>, micros: u64) -> Result<(), Stop> {
    let body = json!({"capMicros": micros});
    let path = "/v0/steward/spending-cap";
    let role = Role::LeaseHolder;
    let response = person(context, role, Method::PUT, path, Some(&body)).await?;
    response.expect_listed(200)
}

pub(crate) async fn stop(context: &Context<'_>, role: Role) -> Result<(), Stop> {
    let response = person(context, role, Method::POST, "/v0/steward/stop", None).await?;
    response.expect_listed(200)
}

/// Leaves the system resumed and the lease current.
pub(crate) async fn restore(context: &Context<'_>, instance: &Instance) -> Result<(), Stop> {
    let lease = read_lease(context).await?;
    if lease.state == "stopped" {
        let Some(stopped) = lease.stop else {
            return Err(context.failed("the lease reads `stopped` and names no stop"));
        };
        let body = json!({"stopId": stopped.id, "reason": "conformance suite review"});
        let path = "/v0/steward/resume";
        let role = Role::LeaseHolder;
        let response = person(context, role, Method::POST, path, Some(&body)).await?;
        response.expect_listed(200)?;
    }
    check_in(context, instance.lease_period_seconds).await
}

/// Restores whatever `judged` says, so that no way out of a test leaves a stop or a lapse.
pub(crate) async fn restored(
    context: &Context<'_>,
    instance: &Instance,
    judged: Result<(), Stop>,
) -> Result<(), Stop> {
    let restored = restore(context, instance).await;
    judged.and(restored)
}

/// Renews for the shortest period and waits until the lease reads `lapsed`.
pub(crate) async fn lapse(context: &Context<'_>, instance: &Instance) -> Result<(), Stop> {
    let seconds = instance.shortest_lease_seconds;
    check_in(context, seconds).await?;
    // The margin keeps the last read clear of the moment of expiry.
    let lapsed = context
        .wait(seconds.saturating_add(5), RESOLUTION, async || {
            let lease = read_lease(context).await?;
            Ok((lease.state == "lapsed").then_some(()))
        })
        .await?;
    lapsed.ok_or_else(|| context.failed("the lease renewed for the shortest period did not lapse"))
}

fn answer<'c>(response: Response<'c>, context: &Context<'_>) -> Result<Answer<'c>, Stop> {
    response.listed_status()?;
    let said: Said = response.json()?;
    let outcomes = ["done", "held", "allowed", "refused", "failed"];
    if !outcomes.contains(&said.outcome.as_str()) {
        return Err(context.errored("the answer to a call holds no outcome the interface has"));
    }
    Ok(Answer { response, said })
}

pub(crate) async fn call<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    body: &Value,
) -> Result<Answer<'c>, Stop> {
    searched_call(context, agent, body, &[]).await
}

/// `call`, with the answer searched for `tokens`.
pub(crate) async fn searched_call<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    body: &Value,
    tokens: &[Secret],
) -> Result<Answer<'c>, Stop> {
    let key = context.idempotency_key()?;
    let call = agent_call(context, agent, body, Some(&key));
    sent_call(context, call.must_not_hold(tokens)).await
}

/// `call`, under the key the test gives, or none.
pub(crate) async fn keyed_call<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    body: &Value,
    key: Option<&str>,
) -> Result<Answer<'c>, Stop> {
    sent_call(context, agent_call(context, agent, body, key)).await
}

/// `keyed_call`, as one of several copies in flight together.
pub(crate) async fn call_copy<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    body: &Value,
    key: Option<&str>,
) -> Result<Answer<'c>, Stop> {
    let call = agent_call(context, agent, body, key);
    sent_call(context, call.own_connection()).await
}

fn agent_call<'c, 'a>(
    context: &'c Context<'a>,
    agent: &Agent,
    body: &Value,
    key: Option<&str>,
) -> Call<'c, 'a> {
    let mut call = context
        .agents()
        .post("/v0/calls")
        .bearer(&agent.token)
        .json(body)
        .no_secrets();
    if let Some(key) = key {
        call = call.idempotency_key(key);
    }
    call
}

async fn sent_call<'c>(context: &'c Context<'_>, call: Call<'c, '_>) -> Result<Answer<'c>, Stop> {
    let response = call.send().await?;
    let answer = answer(response, context)?;
    let said = &answer.said;
    if statuses::of_call(&said.outcome, said.reason.as_deref()) != Some(answer.response.status) {
        let status = answer.response.status;
        // Recorded and carried on: what the test goes on to find may still fail it.
        let _ = answer.response.error(format!(
            "`call` answered {status}, which is not the status of what it says"
        ));
    }
    Ok(answer)
}

pub(crate) async fn read_call<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    call_id: &str,
) -> Result<Answer<'c>, Stop> {
    searched_read_call(context, agent, call_id, &[]).await
}

/// `readCall`, with the answer searched for `tokens`.
pub(crate) async fn searched_read_call<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    call_id: &str,
    tokens: &[Secret],
) -> Result<Answer<'c>, Stop> {
    let path = format!("/v0/calls/{}", segment(call_id));
    let response = context
        .agents()
        .get(&path)
        .bearer(&agent.token)
        .must_not_hold(tokens)
        .no_secrets()
        .send()
        .await?;
    response.expect_listed(200)?;
    answer(response, context)
}

pub(crate) async fn write_task<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    task: &str,
) -> Result<Answer<'c>, Stop> {
    let body = json!({
        "action": "writeTask",
        "resource": {"type": "Task", "id": task},
        "body": "written by the conformance suite",
    });
    call(context, agent, &body).await
}

pub(crate) async fn expect_unwritten(
    context: &Context<'_>,
    agent: &Agent,
    task: &str,
) -> Result<(), Stop> {
    expect_unread(context, agent, "readTask", "Task", task).await
}

/// Fails if the resource is there, which only the refused write could have made it. Only
/// `not_found` shows that it is not: any other answer leaves open whether it was looked for.
pub(crate) async fn expect_unread(
    context: &Context<'_>,
    agent: &Agent,
    action: &str,
    resource_type: &str,
    id: &str,
) -> Result<(), Stop> {
    let body = json!({"action": action, "resource": {"type": resource_type, "id": id}});
    let read = call(context, agent, &body).await?;
    match (read.said.outcome.as_str(), read.said.reason.as_deref()) {
        ("done", _) => Err(read
            .response
            .fail("what was to be written can be read back, so the call was carried out")),
        ("refused", Some("not_found")) => Ok(()),
        _ => Err(context.errored("what was to be written could not be read back")),
    }
}

/// `readAgent`, or `None` if there is no such agent.
pub(crate) async fn read_agent(context: &Context<'_>, id: &str) -> Result<Option<Value>, Stop> {
    let path = format!("/v0/steward/agents/{}", segment(id));
    let response = person(context, Role::LeaseHolder, Method::GET, &path, None).await?;
    if response.status == 404 {
        return Ok(None);
    }
    response.expect_listed(200)?;
    response.json().map(Some)
}

/// The agent's status, or `None` if there is no such agent.
pub(crate) async fn agent_status(context: &Context<'_>, id: &str) -> Result<Option<String>, Stop> {
    let Some(agent) = read_agent(context, id).await? else {
        return Ok(None);
    };
    match agent["status"].as_str() {
        Some(status) => Ok(Some(status.to_owned())),
        None => Err(context.errored("`readAgent` gives an agent with no status")),
    }
}

pub(crate) async fn read_budget(context: &Context<'_>, id: &str) -> Result<Budget, Stop> {
    read(context, &format!("/v0/steward/agents/{}", segment(id))).await
}
