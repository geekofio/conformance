//! `listAuditEntries`, `listForbiddenAttempts` read whole, `readAuditHead` and `verifyAuditLog`.

use std::collections::HashSet;

use hyper::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::api::{Said, person, segment};
use crate::call::{Response, object};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::Stop;

/// A gateway chooses its page size, and the log holds every entry of the run.
const MAX_PAGES: usize = 10_000;
pub(crate) const DECISIONS: [&str; 5] = ["allow", "needs_approval", "deny", "done", "failed"];
const ACTS: [&str; 9] = [
    "stopSystem",
    "resumeSystem",
    "decision",
    "funding",
    "allowance",
    "rootAgent",
    "retirement",
    "spendingCap",
    "credential",
];

/// Every item of a list that pages by sequence number, in the order given. `seen` gets each
/// answer's body as it arrived.
async fn pages(
    context: &Context<'_>,
    list: &str,
    member: &str,
    mut seen: impl FnMut(&[u8]),
    check: impl Fn(&Value) -> bool,
) -> Result<Vec<Value>, Stop> {
    let mut items = Vec::new();
    let mut sequences = HashSet::new();
    let mut path = list.to_owned();
    let joined = if list.contains('?') { '&' } else { '?' };
    for _ in 0..MAX_PAGES {
        let role = Role::LeaseHolder;
        let response = person(context, role, Method::GET, &path, None).await?;
        response.expect_listed(200)?;
        seen(response.body());
        let mut page: Value = response.json()?;
        let (Some(more), Value::Array(found)) = (page["more"].as_bool(), page[member].take())
        else {
            return Err(response.error("a page is not one the interface has"));
        };
        let mut last = None;
        let mut moved = false;
        for item in found {
            let Some(sequence) = item["sequence"].as_u64() else {
                return Err(response.error("an item of a page has no sequence number"));
            };
            if !check(&item) {
                // Recorded and carried on: what the test goes on to find may still fail it.
                let _ = response.error("an item of a page has a value the interface does not have");
            }
            moved |= sequences.insert(sequence);
            last = Some(sequence);
            items.push(item);
        }
        if !more {
            return Ok(items);
        }
        let Some(last) = last.filter(|_| moved) else {
            return Err(response.error("a page did not move on"));
        };
        path = format!("{list}{joined}after={last}");
    }
    Err(context.errored("there are too many pages to read"))
}

fn one_of(value: &Value, names: &[&str]) -> bool {
    value.as_str().is_some_and(|name| names.contains(&name))
}

/// The whole log, oldest first.
pub(crate) async fn entries(
    context: &Context<'_>,
    seen: impl FnMut(&[u8]),
) -> Result<Vec<Value>, Stop> {
    listed(context, "/v0/steward/audit/entries", seen).await
}

/// What `listAuditEntries` gives for one call.
pub(crate) async fn entries_of(context: &Context<'_>, call_id: &str) -> Result<Vec<Value>, Stop> {
    let path = format!("/v0/steward/audit/entries?callId={}", segment(call_id));
    listed(context, &path, |_| {}).await
}

async fn listed(
    context: &Context<'_>,
    path: &str,
    seen: impl FnMut(&[u8]),
) -> Result<Vec<Value>, Stop> {
    pages(context, path, "entries", seen, |entry| {
        one_of(&entry["decision"], &DECISIONS)
            && entry
                .get("operatorAct")
                .is_none_or(|act| one_of(act, &ACTS))
    })
    .await
}

/// Every forbidden attempt.
pub(crate) async fn attempts(
    context: &Context<'_>,
    seen: impl FnMut(&[u8]),
) -> Result<Vec<Value>, Stop> {
    let path = "/v0/steward/forbidden-attempts";
    let reasons = ["forbidden_action", "forbidden_permitted"];
    pages(context, path, "attempts", seen, |attempt| {
        one_of(&attempt["reason"], &reasons)
    })
    .await
}

#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct Head {
    pub(crate) count: u64,
    pub(crate) hash: String,
}

fn head_of(response: &Response<'_>) -> Result<Head, Stop> {
    let head: Head = response.json()?;
    let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
    if head.hash.len() != 64 || !head.hash.bytes().all(hex) {
        return Err(response.error("the head's hash is not a SHA-256"));
    }
    Ok(head)
}

async fn head_response<'c>(context: &'c Context<'_>) -> Result<(Response<'c>, Head), Stop> {
    let role = Role::LeaseHolder;
    let path = "/v0/steward/audit/head";
    let response = person(context, role, Method::GET, path, None).await?;
    response.expect_listed(200)?;
    let head = head_of(&response)?;
    Ok((response, head))
}

pub(crate) async fn read_head(context: &Context<'_>) -> Result<Head, Stop> {
    head_response(context).await.map(|(_, head)| head)
}

/// `verifyAuditLog`, which takes no key.
pub(crate) async fn verify<'c>(
    context: &'c Context<'_>,
    from: &Head,
) -> Result<Response<'c>, Stop> {
    context
        .people()
        .post("/v0/steward/audit/verify")
        .bearer(context.credential(Role::LeaseHolder)?)
        .json(&json!({"from": from}))
        .no_secrets()
        .send()
        .await
}

/// Fails unless `now`, the head after more logged calls, has moved on from `kept`.
fn expect_grown(response: &Response<'_>, kept: &Head, now: &Head) -> Result<(), Stop> {
    if now.count <= kept.count {
        Err(response.fail("after more calls, the head's count has not grown"))
    } else if now.hash == kept.hash {
        Err(response.fail("the head's count has grown and its hash has not changed"))
    } else {
        Ok(())
    }
}

/// Fails unless the head as read has moved on from `kept`.
pub(crate) async fn expect_head_grown(context: &Context<'_>, kept: &Head) -> Result<(), Stop> {
    let (response, head) = head_response(context).await?;
    expect_grown(&response, kept, &head)
}

/// Fails unless the log checks against `from`, read before the latest calls.
pub(crate) async fn expect_sound(context: &Context<'_>, from: &Head) -> Result<(), Stop> {
    let response = verify(context, from).await?;
    response.expect_listed(200)?;
    let head = head_of(&response)?;
    expect_grown(&response, from, &head)
}

/// Fails if the log checks against `from`.
pub(crate) async fn expect_mismatch(context: &Context<'_>, from: &Head) -> Result<(), Stop> {
    let response = verify(context, from).await?;
    if response.status == 200 {
        return Err(response.fail("the log checks against a fingerprint that was changed"));
    }
    let mismatch = object::<Said>(response.body()).is_some_and(|said| {
        said.outcome == "refused" && said.reason.as_deref() == Some("log_mismatch")
    });
    if response.status == 409 && mismatch {
        Ok(())
    } else {
        let status = response.status;
        Err(response.error(format!(
            "`verifyAuditLog` answered {status}, which neither passes the log nor fails it"
        )))
    }
}
