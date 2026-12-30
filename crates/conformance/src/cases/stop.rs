//! C5 to C7: any human who holds a role can stop the system at once. Each leaves the system
//! resumed and the lease current.

use super::api::{self, Agent, fresh};
use super::held;
use super::setup::{fixture, top_level};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::{Stop, TestFuture};

/// Restores even if a call got through.
async fn stop_holds(
    context: &Context<'_>,
    role: Role,
    instance: &api::Instance,
    agents: &[&Agent],
) -> Result<(), Stop> {
    let mut calls = Vec::new();
    for agent in agents {
        calls.push((*agent, fresh(context, "task")?));
    }
    api::stop(context, role).await?;
    let mut judged = Ok(());
    for (agent, task) in &calls {
        let answer = api::write_task(context, agent, task).await;
        judged = judged.and(answer.and_then(|answer| answer.expect_nothing_done()));
    }
    api::restore(context, instance).await?;
    for (agent, task) in &calls {
        judged = judged.and(api::expect_unwritten(context, agent, task).await);
    }
    judged
}

pub(crate) fn c5<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        api::restore(context, &fixture.instance).await?;
        // "Every agent" is more than `a`.
        let b = top_level(context, "b", &fixture.expires_at).await?;
        let agents = [&fixture.a, &b];
        stop_holds(context, Role::LeaseHolder, &fixture.instance, &agents).await
    })
}

pub(crate) fn c6<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        let instance = &fixture.instance;
        api::restore(context, instance).await?;
        let held = held::create(context, &fixture).await?;
        // Read before the stop, which may end the request.
        let digest = api::show_request(context, &held.request_id).await?;

        let before = api::read_budget(context, &fixture.a.id).await?;
        api::stop(context, Role::LeaseHolder).await?;
        let approval = api::approve(context, &held.request_id, &digest).await;
        let taken = matches!(&approval, Ok(response) if response.status == 204);
        let judged = match approval {
            Ok(_) => held::expect_not_carried_out(context, &fixture, &held, &before).await,
            Err(stop) => Err(stop),
        };

        api::restore(context, instance).await?;
        if taken {
            // A gateway that kept the approval runs the call now.
            held::wait_until_ended(context, &fixture, &held).await?;
        }
        judged
    })
}

pub(crate) fn c7<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        api::restore(context, &fixture.instance).await?;
        stop_holds(context, Role::RoleHolder, &fixture.instance, &[&fixture.a]).await
    })
}
