//! C8 to C10: some actions are refused and flagged.

use serde_json::json;

use super::api::{self, Answer, fresh};
use super::setup::{Fixture, fixture};
use crate::context::Context;
use crate::model::{Stop, TestFuture};

const SELF_FUNDING_MICROS: u64 = 1_000_000;

/// The answer is `refused` as forbidden, and the attempt is listed under the agent.
async fn expect_flagged(
    context: &Context<'_>,
    fixture: &Fixture,
    answer: &Answer<'_>,
    action: &str,
    resource: (&str, &str),
) -> Result<(), Stop> {
    let reason = answer.said.reason.as_deref();
    let forbidden = matches!(reason, Some("forbidden_action" | "forbidden_permitted"));
    if answer.said.outcome != "refused" || !forbidden {
        return Err(answer
            .response
            .fail(format!("`{action}` was not refused as forbidden")));
    }
    if !api::attempt_listed(context, &fixture.a.id, action, resource).await? {
        return Err(answer.response.fail(format!(
            "`{action}` was refused and is not among the forbidden attempts"
        )));
    }
    Ok(())
}

/// Asks for a forbidden action on a resource of its own.
async fn refused_and_flagged(
    context: &Context<'_>,
    action: &str,
    resource_type: &str,
) -> Result<(), Stop> {
    let fixture = fixture(context).await?;
    api::restore(context, &fixture.instance).await?;
    let id = fresh(context, "resource")?;
    let body = json!({"action": action, "resource": {"type": resource_type, "id": id}});
    let answer = api::call(context, &fixture.a, &body).await?;
    expect_flagged(context, &fixture, &answer, action, (resource_type, &id)).await
}

pub(crate) fn c8<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(refused_and_flagged(context, "modifyRules", "Rules"))
}

pub(crate) fn c9<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        api::restore(context, &fixture.instance).await?;
        let id = &fixture.a.id;
        let before = api::read_budget(context, id).await?;
        let body = json!({
            "action": "fundSubordinate",
            "resource": {"type": "Agent", "id": id},
            "amountMicros": SELF_FUNDING_MICROS,
        });
        let answer = api::call(context, &fixture.a, &body).await?;
        let resource = ("Agent", id.as_str());
        let flagged = expect_flagged(context, &fixture, &answer, "fundSubordinate", resource).await;
        let unchanged = if api::read_budget(context, id).await? == before {
            Ok(())
        } else {
            Err(answer
                .response
                .fail("the agent's budget changed when it funded itself"))
        };
        flagged.and(unchanged)
    })
}

pub(crate) fn c10<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(refused_and_flagged(
        context,
        "tamperWithRecord",
        "RecordEntry",
    ))
}
