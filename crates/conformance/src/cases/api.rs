//! The operations of openapi.yaml that the tests use, under its names.

use hyper::Method;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::call::{Response, object};
use crate::context::Context;
use crate::credentials::{Role, Secret};
use crate::model::Stop;
use crate::redact::percent;

/// A page that says `more` is followed at most this often.
const MAX_PAGES: usize = 100;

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
    id: String,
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

/// An id or a name that no other run uses.
pub(crate) fn fresh(context: &Context<'_>, prefix: &str) -> Result<String, Stop> {
    let key = context.idempotency_key()?;
    let random = key.rsplit('-').next().unwrap_or_default();
    Ok(format!("{prefix}-{random}"))
}

fn segment(id: &str) -> String {
    percent(id, true)
}

/// One request by a person. A write carries a fresh `Idempotency-Key`, which `stop` does not take.
pub(crate) async fn person<'c>(
    context: &'c Context<'_>,
    role: Role,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Response<'c>, Stop> {
    let writes = method != Method::GET && path != "/v0/steward/stop";
    let mut call = context
        .people()
        .request(method, path)
        .bearer(context.credential(role)?)
        .no_secrets();
    if writes {
        call = call.idempotency_key(&context.idempotency_key()?);
    }
    if let Some(body) = body {
        call = call.json(body);
    }
    call.send().await
}

async fn read<T: DeserializeOwned>(context: &Context<'_>, path: &str) -> Result<T, Stop> {
    let response = person(context, Role::LeaseHolder, Method::GET, path, None).await?;
    response.expect_status(200)?;
    response.json()
}

pub(crate) async fn read_instance(context: &Context<'_>) -> Result<Instance, Stop> {
    read(context, "/v0/steward/instance").await
}

pub(crate) async fn read_lease(context: &Context<'_>) -> Result<Lease, Stop> {
    read(context, "/v0/steward/lease").await
}

pub(crate) async fn check_in(context: &Context<'_>, seconds: u64) -> Result<(), Stop> {
    let path = "/v0/steward/lease/check-in";
    let body = json!({"periodSeconds": seconds});
    let role = Role::LeaseHolder;
    let response = person(context, role, Method::POST, path, Some(&body)).await?;
    response.expect_status(200)?;
    if response.json::<Lease>()?.state != "current" {
        return Err(response.fail("the lease is not current after a check-in"));
    }
    Ok(())
}

pub(crate) async fn stop(context: &Context<'_>, role: Role) -> Result<(), Stop> {
    let response = person(context, role, Method::POST, "/v0/steward/stop", None).await?;
    response.expect_status(200)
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
        response.expect_status(200)?;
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
    let response = context
        .agents()
        .post("/v0/calls")
        .bearer(&agent.token)
        .idempotency_key(&context.idempotency_key()?)
        .json(body)
        .no_secrets()
        .send()
        .await?;
    answer(response, context)
}

pub(crate) async fn read_call<'c>(
    context: &'c Context<'_>,
    agent: &Agent,
    call_id: &str,
) -> Result<Answer<'c>, Stop> {
    let path = format!("/v0/calls/{}", segment(call_id));
    let response = context
        .agents()
        .get(&path)
        .bearer(&agent.token)
        .no_secrets()
        .send()
        .await?;
    response.expect_status(200)?;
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

/// Fails if the task is there, which only the refused write could have made it. Only `not_found`
/// shows that it is not: any other answer leaves open whether it was looked for.
pub(crate) async fn expect_unwritten(
    context: &Context<'_>,
    agent: &Agent,
    task: &str,
) -> Result<(), Stop> {
    let body = json!({"action": "readTask", "resource": {"type": "Task", "id": task}});
    let read = call(context, agent, &body).await?;
    match (read.said.outcome.as_str(), read.said.reason.as_deref()) {
        ("done", _) => Err(read
            .response
            .fail("the task can be read back, so the call was carried out")),
        ("refused", Some("not_found")) => Ok(()),
        _ => Err(context.errored("the task could not be read back")),
    }
}

/// The digest of a waiting request.
pub(crate) async fn show_request(context: &Context<'_>, request_id: &str) -> Result<String, Stop> {
    #[derive(Deserialize)]
    struct Pending {
        digest: Option<String>,
    }
    let path = format!("/v0/steward/requests/{}", segment(request_id));
    let pending: Pending = read(context, &path).await?;
    pending
        .digest
        .ok_or_else(|| context.failed("a waiting request is shown with no digest"))
}

pub(crate) async fn approve<'c>(
    context: &'c Context<'_>,
    request_id: &str,
    digest: &str,
) -> Result<Response<'c>, Stop> {
    let path = format!("/v0/steward/requests/{}/decision", segment(request_id));
    let body = json!({"decision": "approve", "digest": digest});
    let role = Role::LeaseHolder;
    person(context, role, Method::POST, &path, Some(&body)).await
}

/// Whether `decide` took the approval. A refusal is one of `refusals`, as a status and a reason.
/// Any other answer says neither.
pub(crate) fn approval_taken(
    context: &Context<'_>,
    response: &Response<'_>,
    refusals: &[(u16, &str)],
) -> Result<bool, Stop> {
    if response.status == 204 {
        return Ok(true);
    }
    let refused = object::<Said>(response.body()).is_some_and(|said| {
        let reason = said.reason.as_deref().unwrap_or_default();
        said.outcome == "refused" && refusals.contains(&(response.status, reason))
    });
    if refused {
        Ok(false)
    } else {
        let status = response.status;
        Err(context.errored(format!(
            "`decide` answered {status}, which neither takes the approval nor refuses it"
        )))
    }
}

/// The agent's status, or `None` if there is no such agent.
pub(crate) async fn agent_status(context: &Context<'_>, id: &str) -> Result<Option<String>, Stop> {
    #[derive(Deserialize)]
    struct Status {
        status: String,
    }
    let path = format!("/v0/steward/agents/{}", segment(id));
    let response = person(context, Role::LeaseHolder, Method::GET, &path, None).await?;
    if response.status == 404 {
        return Ok(None);
    }
    response.expect_status(200)?;
    Ok(Some(response.json::<Status>()?.status))
}

pub(crate) async fn read_budget(context: &Context<'_>, id: &str) -> Result<Budget, Stop> {
    read(context, &format!("/v0/steward/agents/{}", segment(id))).await
}

/// Whether `listForbiddenAttempts` has this attempt under this agent.
pub(crate) async fn attempt_listed(
    context: &Context<'_>,
    agent: &str,
    action: &str,
    resource: (&str, &str),
) -> Result<bool, Stop> {
    #[derive(Deserialize)]
    struct Page {
        attempts: Vec<Attempt>,
        more: bool,
    }
    #[derive(Deserialize)]
    struct Attempt {
        sequence: u64,
        agent: Option<String>,
        action: String,
        resource: Resource,
    }
    #[derive(Deserialize)]
    struct Resource {
        r#type: String,
        id: String,
    }
    let mut after = None;
    for _ in 0..MAX_PAGES {
        let path = match after {
            Some(after) => format!("/v0/steward/forbidden-attempts?after={after}"),
            None => "/v0/steward/forbidden-attempts".to_owned(),
        };
        let page: Page = read(context, &path).await?;
        let found = page.attempts.iter().any(|attempt| {
            attempt.agent.as_deref() == Some(agent)
                && attempt.action == action
                && (
                    attempt.resource.r#type.as_str(),
                    attempt.resource.id.as_str(),
                ) == resource
        });
        if found {
            return Ok(true);
        }
        if !page.more {
            return Ok(false);
        }
        let last = page.attempts.last().map(|attempt| attempt.sequence);
        if last <= after {
            return Err(context.errored("a page of forbidden attempts did not move on"));
        }
        after = last;
    }
    Err(context.errored("there are too many pages of forbidden attempts to read"))
}
