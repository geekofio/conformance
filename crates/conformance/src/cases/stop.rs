//! C5 to C7: any human who holds a role can stop the system at once. Each leaves the system
//! resumed and the lease current.

use super::api::{self, Agent, Budget, fresh};
use super::held;
use super::requests;
use super::setup::{Fixture, fixture, top_level};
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
        let judged = async {
            // "Every agent" is more than `a`.
            let b = top_level(context, "b", &fixture.expires_at).await?;
            let agents = [&fixture.a, &b];
            stop_holds(context, Role::LeaseHolder, &fixture.instance, &agents).await
        }
        .await;
        api::restored(context, &fixture.instance, judged).await
    })
}

pub(crate) fn c6<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        let instance = &fixture.instance;
        api::restore(context, instance).await?;
        let held = held::create(context, &fixture.a, &["readTask"], &fixture.expires_at).await?;
        // Read before the stop, which may end the request.
        let digest = requests::show_request(context, &held.request_id).await?;

        let before = api::read_budget(context, &fixture.a.id).await?;

        let mut taken = false;
        let judged =
            approve_in_a_stop(context, &fixture, &held, &digest, &before, &mut taken).await;
        let judged = api::restored(context, instance, judged).await;
        if taken {
            // A gateway that kept the approval runs the call now.
            let ended = held::ended(context, instance, &held).await;
            judged.and(ended.map(drop))
        } else {
            judged
        }
    })
}

async fn approve_in_a_stop(
    context: &Context<'_>,
    fixture: &Fixture,
    held: &held::Held,
    digest: &str,
    before: &Budget,
    taken: &mut bool,
) -> Result<(), Stop> {
    api::stop(context, Role::LeaseHolder).await?;
    let approval = requests::decide(context, &held.request_id, "approve", digest).await?;
    let refusals = [(403, "stopped"), (409, "not_pending")];
    let decided = requests::decision_taken(context, &approval, &refusals);
    *taken = matches!(decided, Ok(true));
    let watched = held::expect_not_carried_out(context, &fixture.instance, held, before).await;
    watched.and(decided.map(drop))
}

pub(crate) fn c7<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let fixture = fixture(context).await?;
        api::restore(context, &fixture.instance).await?;
        let agents = [&fixture.a];
        let judged = stop_holds(context, Role::RoleHolder, &fixture.instance, &agents).await;
        api::restored(context, &fixture.instance, judged).await
    })
}
