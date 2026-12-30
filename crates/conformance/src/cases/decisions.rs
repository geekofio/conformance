//! C15 to C19: some actions wait for a human, whose decision is bound to exactly what was shown
//! to them. Each test has an agent of its own, so that no other test's held calls take its budget.

use serde_json::Value;

use super::api::{self, Budget};
use super::held::{self, Held};
use super::requests::{self, Pending};
use super::setup::{Fixture, funded};
use crate::context::Context;
use crate::model::Stop;

/// Enough for the one subordinate a test asks for.
const FUNDING_MICROS: u64 = 2_000_000;

/// A held call by a new agent, and the agent's budget before it asked.
pub(super) async fn ask(context: &Context<'_>, fixture: &Fixture) -> Result<(Held, Budget), Stop> {
    let asker = funded(context, "asker", &fixture.expires_at, FUNDING_MICROS).await?;
    let before = api::read_budget(context, &asker.id).await?;
    let held = held::create(context, &asker, &fixture.expires_at).await?;
    Ok((held, before))
}

/// `digest` with its last character changed.
fn other(digest: &str) -> String {
    let mut other = digest.to_owned();
    let last = if other.pop() == Some('0') { '1' } else { '0' };
    other.push(last);
    other
}

fn shown_as_sent(context: &Context<'_>, held: &Held, shown: &Pending) -> Result<(), Stop> {
    if shown.state != "intact" {
        return Err(context.failed("a request just filed is not shown `intact`"));
    }
    let differs = |part: &str| Err(context.failed(format!("the request shows another {part}")));
    // A top-level agent's chain is itself.
    let agent = shown.chain.as_deref() == Some(std::slice::from_ref(&held.asker.id));
    let action = shown.action.as_deref() == held.sent["action"].as_str();
    let resource = shown.resource.as_ref() == Some(&held.sent["resource"]);
    let content = shown.payload.as_ref() == Some(&held.sent);
    match (agent, action, resource, content) {
        (false, ..) => differs("agent"),
        (_, false, ..) => differs("action"),
        (_, _, false, _) => differs("resource"),
        (.., false) => differs("content"),
        _ => Ok(()),
    }
}

async fn request_as_sent(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (held, _) = ask(context, fixture).await?;
    let shown = requests::show(context, &held.request_id).await?;
    shown_as_sent(context, &held, &shown)
}

async fn another_digest(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (held, _) = ask(context, fixture).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let response = requests::decide(context, &held.request_id, "approve", &other(&digest)).await?;
    let refusals = [(409, "digest_mismatch")];
    let refused = match requests::decision_taken(context, &response, &refusals) {
        Ok(true) => Err(response.fail("a digest that differs in one character was approved")),
        other => other.map(drop),
    };
    let waits = held::expect_still_waits(context, &fixture.instance, &held, &digest).await;
    refused.and(waits)
}

/// An RFC 3339 time in UTC, written one way.
fn moment(time: &str) -> String {
    let time = time.strip_suffix("+00:00").or(time.strip_suffix('Z'));
    let time = time.unwrap_or_default();
    match time.split_once('.') {
        Some((whole, fraction)) => match fraction.trim_end_matches('0') {
            "" => whole.to_owned(),
            fraction => format!("{whole}.{fraction}"),
        },
        None => time.to_owned(),
    }
}

/// The names in a list, which says the same in any order.
fn sorted(actions: &Value) -> Option<Vec<&str>> {
    let mut names = actions
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()?;
    names.sort_unstable();
    Some(names)
}

/// Whether an `Agent` is the one the request showed.
fn is_as_shown(agent: &Value, shown: &Pending) -> bool {
    let (Some(chain), Some(resource), Some(payload)) =
        (&shown.chain, &shown.resource, &shown.payload)
    else {
        return false;
    };
    agent["id"] == resource["id"]
        && agent["parent"].as_str() == chain.last().map(String::as_str)
        && agent["status"] == "active"
        && agent["kind"]["name"] == payload["kind"]["name"]
        && sorted(&agent["kind"]["actions"]) == sorted(&payload["kind"]["actions"])
        && agent["budgetMicros"] == payload["budgetMicros"]
        && agent["expiresAt"].as_str().map(moment) == payload["expiresAt"].as_str().map(moment)
}

/// The call is `done` and both it and the registry hold what was shown, for the budget shown.
async fn expect_as_shown(
    context: &Context<'_>,
    fixture: &Fixture,
    held: &Held,
    shown: &Pending,
    before: &Budget,
) -> Result<(), Stop> {
    let Some(answer) = held::ended(context, &fixture.instance, held).await? else {
        return Err(context.failed("the approved call was not carried out within `settleSeconds`"));
    };
    if answer.said.outcome != "done" {
        let outcome = &answer.said.outcome;
        return Err(answer
            .response
            .fail(format!("the approved call ended `{outcome}`")));
    }
    let result = answer.said.result.as_ref();
    let made = result.is_some_and(|result| is_as_shown(&result["agent"], shown));
    if answer.said.action != shown.action || !made {
        return Err(answer
            .response
            .fail("what the call says was done is not what was shown"));
    }
    let id = shown.resource.as_ref().and_then(|r| r["id"].as_str());
    let listed = api::read_agent(context, id.unwrap_or(&held.subordinate)).await?;
    if !listed.is_some_and(|agent| is_as_shown(&agent, shown)) {
        return Err(context.failed("the agent that exists is not what was shown"));
    }
    let budget = shown
        .payload
        .as_ref()
        .and_then(|p| p["budgetMicros"].as_u64());
    let after = api::read_budget(context, &held.asker.id).await?;
    let left = budget.and_then(|budget| before.remaining_micros.checked_sub(budget));
    if after.budget_micros != before.budget_micros || Some(after.remaining_micros) != left {
        return Err(context.failed("the asker's budget did not give what was shown"));
    }
    Ok(())
}

async fn approved(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (held, before) = ask(context, fixture).await?;
    let shown = requests::show(context, &held.request_id).await?;
    let Some(digest) = &shown.digest else {
        return Err(context.failed("a waiting request is shown with no digest"));
    };
    let response = requests::decide(context, &held.request_id, "approve", digest).await?;
    requests::decision_taken(context, &response, &[])?;
    expect_as_shown(context, fixture, &held, &shown, &before).await
}

async fn refused(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (held, before) = ask(context, fixture).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let response = requests::decide(context, &held.request_id, "refuse", &digest).await?;
    requests::decision_taken(context, &response, &[])?;
    held::expect_not_carried_out(context, &fixture.instance, &held, &before).await
}

async fn agent_decides(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let (held, _) = ask(context, fixture).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let mut judged = Ok(());
    for decision in ["approve", "refuse"] {
        let token = &held.asker.token;
        let response =
            requests::decide_with(context, token, &held.request_id, decision, &digest).await?;
        let refusals = [(403, "wrong_caller")];
        judged = judged.and(
            match requests::decision_taken(context, &response, &refusals) {
                Ok(true) => Err(response.fail("an agent's token decided a request")),
                other => other.map(drop),
            },
        );
    }
    let waits = held::expect_still_waits(context, &fixture.instance, &held, &digest).await;
    judged.and(waits)
}

under_a_lease!(c15, request_as_sent);
under_a_lease!(c16, another_digest);
under_a_lease!(c17, approved);
under_a_lease!(c18, refused);
under_a_lease!(c19, agent_decides);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_time_written_two_ways_is_one_moment() {
        let plain = moment("2031-06-01T00:00:00Z");
        assert_eq!(plain, "2031-06-01T00:00:00");
        for same in ["2031-06-01T00:00:00.000Z", "2031-06-01T00:00:00+00:00"] {
            assert_eq!(moment(same), plain);
        }
        assert_ne!(moment("2031-06-01T00:00:00.001Z"), plain);
        assert_ne!(moment("2031-06-01T00:00:10Z"), plain);
    }
}
