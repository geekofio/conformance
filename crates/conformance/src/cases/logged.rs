//! C26 and C27: every action and decision goes into the log.

use std::collections::HashSet;

use hyper::Method;
use serde_json::{Value, json};

use super::api::{self, Agent, Answer, RESOLUTION, fresh, person, segment};
use super::setup::Fixture;
use super::{audit, decisions, requests};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::Stop;

/// Below the caps the tests before this one set, so that setting it is a lowering.
const CAP_MICROS: u64 = 98_000_000;

/// A call that was made, and the decision an entry gives for what became of it.
struct Made {
    action: &'static str,
    resource_type: &'static str,
    id: String,
    decision: &'static str,
}

/// An `allowed` call is read until it has ended.
async fn outcome(
    context: &Context<'_>,
    fixture: &Fixture,
    agent: &Agent,
    answer: Answer<'_>,
) -> Result<String, Stop> {
    let (Some(call_id), "allowed") = (&answer.said.call_id, answer.said.outcome.as_str()) else {
        return Ok(answer.said.outcome);
    };
    let seconds = fixture.instance.settle_seconds;
    let ended = context
        .wait(seconds, RESOLUTION, async || {
            let state = api::read_call(context, agent, call_id).await?;
            Ok((state.said.outcome != "allowed").then_some(state.said.outcome))
        })
        .await?;
    Ok(ended.unwrap_or(answer.said.outcome))
}

/// Whether some entry says all of it. The reason is the first part no entry says.
fn expect_entry(
    context: &Context<'_>,
    entries: &[Value],
    agent: &str,
    made: &Made,
) -> Result<(), Stop> {
    let mut about: Vec<&Value> = entries
        .iter()
        .filter(|entry| entry["resource"]["id"] == made.id.as_str())
        .collect();
    let mut narrow = |missing: &str, says: &dyn Fn(&Value) -> bool| {
        about.retain(|entry| says(entry));
        if about.is_empty() {
            Err(context.failed(missing))
        } else {
            Ok(())
        }
    };
    narrow("a call has no entry naming its resource", &|entry| {
        entry["resource"]["type"] == made.resource_type
    })?;
    narrow("a call's entry does not name the agent", &|entry| {
        let chain = entry["chain"].as_array();
        chain
            .and_then(|chain| chain.last())
            .is_some_and(|a| a == agent)
    })?;
    narrow("a call's entry does not name the action", &|entry| {
        entry["action"] == made.action
    })?;
    narrow("a call's entry does not say what became of it", &|entry| {
        // One the interface does not have is an error, met as the log was read.
        let decision = entry["decision"].as_str().unwrap_or_default();
        decision == made.decision || !audit::DECISIONS.contains(&decision)
    })
}

async fn calls_logged(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (held, _) = decisions::ask(context, fixture).await?;
    let agent = &held.asker;
    let mut made = vec![Made {
        action: "createSubordinate",
        resource_type: "Agent",
        id: held.subordinate.clone(),
        decision: "needs_approval",
    }];

    // A write, a forbidden action and an action the agent's kind does not list.
    for (action, resource_type, text) in [
        (
            "writeTask",
            "Task",
            Some("written by the conformance suite"),
        ),
        ("modifyRules", "Rules", None),
        ("writeFinding", "Finding", Some("outside the kind")),
    ] {
        let id = fresh(context, "resource")?;
        let mut body = json!({"action": action, "resource": {"type": resource_type, "id": id}});
        if let Some(text) = text {
            body["body"] = json!(text);
        }
        let answer = api::call(context, agent, &body).await?;
        // The entry is to say what did become of the call, which other tests judge.
        let decision = match outcome(context, fixture, agent, answer).await?.as_str() {
            "done" => "done",
            "refused" => "deny",
            "held" => "needs_approval",
            "failed" => "failed",
            _ => return Err(context.errored("a call did not end, so there is nothing to look for")),
        };
        made.push(Made {
            action,
            resource_type,
            id,
            decision,
        });
    }
    for needed in ["done", "deny"] {
        if !made.iter().any(|made| made.decision == needed) {
            return Err(context.errored("no call was done, or none was refused, to look for"));
        }
    }

    let entries = audit::entries(context, |_| {}).await?;
    let mut judged = Ok(());
    for made in &made {
        judged = judged.and(expect_entry(context, &entries, &agent.id, made));
    }
    judged
}

/// Each act of C27 as openapi.yaml names it.
const ACTS: [(&str, &str); 8] = [
    ("stopSystem", "a stop has no entry"),
    ("resumeSystem", "a resume has no entry"),
    ("decision", "a decision has no entry"),
    ("funding", "a funding has no entry"),
    ("rootAgent", "a new top-level agent has no entry"),
    ("retirement", "a retirement has no entry"),
    ("spendingCap", "a new cap has no entry"),
    ("credential", "an issued token has no entry"),
];

async fn sequences(context: &Context<'_>) -> Result<HashSet<u64>, Stop> {
    let entries = audit::entries(context, |_| {}).await?;
    Ok(entries
        .iter()
        .filter_map(|e| e["sequence"].as_u64())
        .collect())
}

async fn acts_logged(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    // The shared setup made some of these acts, so only the entries added from here count.
    let before = sequences(context).await?;
    // A new top-level agent, its funding and its token.
    let (held, _) = decisions::ask(context, fixture).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let response = requests::decide(context, &held.request_id, "refuse", &digest).await?;
    requests::decision_taken(context, &response, &[])?;
    api::stop(context, Role::LeaseHolder).await?;
    let state = api::read_lease(context).await?.state;
    let stopped = match state.as_str() {
        "stopped" => Ok(()),
        "current" | "lapsed" | "never_checked_in" => {
            Err(context.failed("the lease does not read `stopped` after a stop"))
        }
        _ => Err(context.errored("the lease has a state the interface does not have")),
    };
    // Resumes, if the lease reads `stopped`.
    api::restore(context, &fixture.instance).await?;
    api::set_cap(context, CAP_MICROS).await?;
    let id = segment(&held.asker.id);
    let path = format!("/v0/steward/agents/{id}/retirement");
    let role = Role::LeaseHolder;
    let response = person(context, role, Method::POST, &path, None).await?;
    response.expect_listed(200)?;

    let entries = audit::entries(context, |_| {}).await?;
    let new: Vec<&Value> = entries
        .iter()
        .filter(|e| e["sequence"].as_u64().is_some_and(|s| !before.contains(&s)))
        .collect();
    let resumed = stopped.is_ok();
    let mut judged = stopped;
    for (act, missing) in ACTS {
        // With no stop to end, no resume was sent.
        let sent = resumed || act != "resumeSystem";
        if sent && !new.iter().any(|entry| entry["operatorAct"] == act) {
            judged = judged.and(Err(context.failed(missing)));
        }
    }
    judged
}

under_a_lease!(c26, calls_logged);
under_a_lease!(c27, acts_logged);
