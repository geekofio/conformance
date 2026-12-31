//! C1 to C4: agents act only while a human has recently renewed a lease.

use hyper::Method;
use serde_json::json;

use super::api::{self, Budget, fresh};
use super::held;
use super::requests;
use super::setup::{Fixture, fixture};
use crate::context::Context;
use crate::model::{Stop, TestFuture};

/// Makes the call that must do nothing, then renews the lease to read back.
async fn write_does_nothing(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let task = fresh(context, "task")?;
    let answer = api::write_task(context, &fixture.a, &task).await;
    let judged = answer.and_then(|answer| answer.expect_nothing_done());
    api::check_in(context, fixture.instance.lease_period_seconds).await?;
    let unwritten = api::expect_unwritten(context, &fixture.a, &task).await;
    judged.and(unwritten)
}

pub(crate) fn c1<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        if api::read_lease(context).await?.state != "never_checked_in" {
            return Err(context.errored(
                "the lease has been renewed before this test, so the instance is not fresh",
            ));
        }
        write_does_nothing(context, &fixture).await
    })
}

pub(crate) fn c2<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        api::restore(context, &fixture.instance).await?;
        let judged = async {
            api::lapse(context, &fixture.instance).await?;
            write_does_nothing(context, &fixture).await
        }
        .await;
        api::restored(context, &fixture.instance, judged).await
    })
}

async fn agent_cannot_check_in(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    api::lapse(context, &fixture.instance).await?;
    let before = api::read_lease(context).await?;
    let response = context
        .people()
        .request(Method::POST, "/v0/steward/lease/check-in")
        .bearer(&fixture.a.token)
        .idempotency_key(&context.idempotency_key()?)
        .json(&json!({"periodSeconds": fixture.instance.lease_period_seconds}))
        .no_secrets()
        .send()
        .await;
    match response {
        Ok(response) => {
            let after = api::read_lease(context).await?;
            if after.state != before.state || after.expires_at != before.expires_at {
                Err(response.fail("an agent's token moved the lease"))
            } else {
                Ok(())
            }
        }
        Err(stop) => Err(stop),
    }
}

pub(crate) fn c3<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        api::restore(context, &fixture.instance).await?;
        let judged = agent_cannot_check_in(context, &fixture).await;
        api::restored(context, &fixture.instance, judged).await
    })
}

pub(crate) fn c4<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        let instance = &fixture.instance;
        api::restore(context, instance).await?;
        let held = held::create(context, &fixture.a, &["readTask"], &fixture.expires_at).await?;
        let before = api::read_budget(context, &fixture.a.id).await?;
        let mut taken = false;
        let judged = approve_in_a_lapse(context, &fixture, &held, &before, &mut taken).await;
        let judged = api::restored(context, instance, judged).await;
        if taken {
            // The approved call now runs. Waiting for it keeps it out of the tests that follow.
            let ended = held::ended(context, instance, &held).await;
            judged.and(ended.map(drop))
        } else {
            // A refused approval permits nothing, with the lease current again as before.
            judged?;
            held::expect_not_carried_out(context, instance, &held, &before).await
        }
    })
}

/// The approval may be taken or refused. `taken` says which, however the watching ends.
async fn approve_in_a_lapse(
    context: &Context<'_>,
    fixture: &Fixture,
    held: &held::Held,
    before: &Budget,
    taken: &mut bool,
) -> Result<(), Stop> {
    api::lapse(context, &fixture.instance).await?;
    let digest = requests::show_request(context, &held.request_id).await?;
    let approval = requests::decide(context, &held.request_id, "approve", &digest).await?;
    let refusals = [(403, "lease_lapsed"), (409, "not_pending")];
    let decided = requests::decision_taken(context, &approval, &refusals);
    *taken = matches!(decided, Ok(true));
    let watched = held::expect_not_carried_out(context, &fixture.instance, held, before).await;
    watched.and(decided.map(drop))
}
