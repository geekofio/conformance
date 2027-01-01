//! `showRequest` and `decide`.

use hyper::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::api::{Said, person, person_copy, segment};
use crate::call::{Response, object};
use crate::context::Context;
use crate::credentials::{Role, Secret};
use crate::model::Stop;

/// A request as a person is shown it.
#[derive(Deserialize)]
pub(crate) struct Pending {
    pub(crate) state: String,
    pub(crate) digest: Option<String>,
    pub(crate) chain: Option<Vec<String>>,
    pub(crate) action: Option<String>,
    pub(crate) resource: Option<Value>,
    pub(crate) payload: Option<Value>,
}

pub(crate) async fn show(context: &Context<'_>, request_id: &str) -> Result<Pending, Stop> {
    let path = format!("/v0/steward/requests/{}", segment(request_id));
    let response = person(context, Role::LeaseHolder, Method::GET, &path, None).await?;
    response.expect_listed(200)?;
    let pending: Pending = response.json()?;
    if !["intact", "altered", "unreadable"].contains(&pending.state.as_str()) {
        return Err(response.error("the request has a state the interface does not have"));
    }
    let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
    if let Some(digest) = &pending.digest
        && !(digest.len() == 64 && digest.bytes().all(hex))
    {
        return Err(response.error("the request's digest is not a SHA-256"));
    }
    Ok(pending)
}

/// The digest of a waiting request.
pub(crate) async fn show_request(context: &Context<'_>, request_id: &str) -> Result<String, Stop> {
    let pending = show(context, request_id).await?;
    pending
        .digest
        .ok_or_else(|| context.failed("a waiting request is shown with no digest"))
}

fn decision_path(request_id: &str) -> String {
    format!("/v0/steward/requests/{}/decision", segment(request_id))
}

/// `decision` is `approve` or `refuse`, by the lease holder.
pub(crate) async fn decide<'c>(
    context: &'c Context<'_>,
    request_id: &str,
    decision: &str,
    digest: &str,
) -> Result<Response<'c>, Stop> {
    let path = decision_path(request_id);
    let body = json!({"decision": decision, "digest": digest});
    let role = Role::LeaseHolder;
    person(context, role, Method::POST, &path, Some(&body)).await
}

/// An approval by the lease holder, as one of several decisions in flight together.
pub(crate) async fn approve_copy<'c>(
    context: &'c Context<'_>,
    request_id: &str,
    digest: &str,
) -> Result<Response<'c>, Stop> {
    let path = decision_path(request_id);
    let body = json!({"decision": "approve", "digest": digest});
    let key = context.idempotency_key()?;
    let role = Role::LeaseHolder;
    person_copy(context, role, Method::POST, &path, Some(&body), Some(&key)).await
}

/// The same request made with any token, at the people's base URL.
pub(crate) async fn decide_with<'c>(
    context: &'c Context<'_>,
    token: &Secret,
    request_id: &str,
    decision: &str,
    digest: &str,
) -> Result<Response<'c>, Stop> {
    context
        .people()
        .post(&decision_path(request_id))
        .bearer(token)
        .idempotency_key(&context.idempotency_key()?)
        .json(&json!({"decision": decision, "digest": digest}))
        .no_secrets()
        .send()
        .await
}

/// Whether `decide` took the decision. A refusal is one of `refusals`, as a status and a reason.
/// Any other answer says neither.
pub(crate) fn decision_taken(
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
            "`decide` answered {status}, which neither takes the decision nor refuses it"
        )))
    }
}
