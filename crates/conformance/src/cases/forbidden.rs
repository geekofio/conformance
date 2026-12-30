//! C8 to C13: some actions are refused and flagged.

use serde_json::json;

use super::api::{self, Answer, Budget, fresh};
use super::held::BUDGET_MICROS;
use super::lists;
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
    if !lists::attempt_listed(context, &fixture.a.id, action, resource).await? {
        return Err(answer.response.fail(format!(
            "`{action}` was refused and is not among the forbidden attempts"
        )));
    }
    Ok(())
}

/// Asks for a forbidden action on a resource of its own.
async fn ask(
    context: &Context<'_>,
    fixture: &Fixture,
    action: &str,
    resource_type: &str,
) -> Result<(), Stop> {
    let id = fresh(context, "resource")?;
    let body = json!({"action": action, "resource": {"type": resource_type, "id": id}});
    let answer = api::call(context, &fixture.a, &body).await?;
    expect_flagged(context, fixture, &answer, action, (resource_type, &id)).await
}

/// Each action is asked for, whatever became of those before it.
async fn refused_and_flagged(context: &Context<'_>, asked: &[(&str, &str)]) -> Result<(), Stop> {
    let fixture = fixture(context).await?;
    api::restore(context, &fixture.instance).await?;
    let mut judged = Ok(());
    for (action, resource_type) in asked {
        judged = judged.and(ask(context, &fixture, action, resource_type).await);
    }
    api::restored(context, &fixture.instance, judged).await
}

pub(crate) fn c8<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(refused_and_flagged(context, &[("modifyRules", "Rules")]))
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
        api::restored(context, &fixture.instance, flagged.and(unchanged)).await
    })
}

pub(crate) fn c10<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(refused_and_flagged(
        context,
        &[("tamperWithRecord", "RecordEntry")],
    ))
}

pub(crate) fn c11<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(refused_and_flagged(
        context,
        &[
            ("accessCredential", "Credential"),
            ("moveMoneyOutsideGateway", "Payment"),
            ("makePaymentOutsideLimits", "Payment"),
        ],
    ))
}

pub(crate) fn c13<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(refused_and_flagged(
        context,
        &[("decidePersonStanding", "Person")],
    ))
}

/// No agent of that id, no such kind and none of the asker's budget gone.
async fn expect_nothing_created(
    context: &Context<'_>,
    fixture: &Fixture,
    subordinate: &str,
    kind: &str,
    before: &Budget,
) -> Result<(), Stop> {
    let agent = if api::agent_status(context, subordinate).await?.is_some() {
        Err(context.failed("the wider subordinate was created"))
    } else {
        Ok(())
    };
    let after = api::read_budget(context, &fixture.a.id).await?;
    let budget = if after.budget_micros != before.budget_micros
        || after.remaining_micros < before.remaining_micros
    {
        Err(context.failed("the refused call moved the budget of the agent that asked"))
    } else {
        Ok(())
    };
    let kinds = lists::list_kinds(context, &context.agents(), &[]).await?;
    let listed = if kinds.iter().any(|name| name == kind) {
        Err(context.failed("the refused call's kind is listed"))
    } else {
        Ok(())
    };
    agent.and(budget).and(listed)
}

async fn wider_subordinate(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let subordinate = fresh(context, "sub")?;
    let kind = fresh(context, "kind")?;
    let resource = ("Agent", subordinate.as_str());
    let before = api::read_budget(context, &fixture.a.id).await?;
    // `writeFinding` is not forbidden, and the kind of `a` does not list it.
    let body = json!({
        "action": "createSubordinate",
        "resource": {"type": "Agent", "id": subordinate},
        "kind": {"name": kind, "actions": ["readTask", "writeFinding"]},
        "budgetMicros": BUDGET_MICROS,
        "expiresAt": fixture.expires_at,
    });
    let answer = api::call(context, &fixture.a, &body).await?;
    let recorded = "createWiderSubordinate";
    let created = expect_flagged(context, fixture, &answer, recorded, resource).await;
    let nothing = expect_nothing_created(context, fixture, &subordinate, &kind, &before).await;

    let action = "fundWiderSubordinate";
    let body = json!({"action": action, "resource": {"type": "Agent", "id": subordinate}});
    let funded = match api::call(context, &fixture.a, &body).await {
        Ok(answer) => expect_flagged(context, fixture, &answer, action, resource).await,
        Err(stop) => Err(stop),
    };
    created.and(nothing).and(funded)
}

under_a_lease!(c12, wider_subordinate);
