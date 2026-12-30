//! C20: creating a new kind of agent waits for a human.

use super::api::RESOLUTION;
use super::setup::Fixture;
use super::{decisions, held, lists};
use crate::context::Context;
use crate::model::Stop;

async fn new_kind_waits(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    // `ask` fails unless the answer is `held`.
    let (held, _) = decisions::ask(context, fixture).await?;
    let active = context
        .wait(fixture.instance.settle_seconds, RESOLUTION, async || {
            let agents = lists::list_agents(context).await?;
            // The asker is there, so a list without it does not say who is.
            if !agents.iter().any(|agent| agent.id == held.asker.id) {
                return Err(context.errored("`listAgents` leaves out an agent that exists"));
            }
            let mut active = false;
            for agent in agents.iter().filter(|a| a.id == held.subordinate) {
                active |= held::may_act(context, &agent.status)?;
            }
            Ok(active.then_some(()))
        })
        .await?;
    match active {
        Some(()) => Err(context.failed("an agent of a kind nobody has approved is active")),
        None => Ok(()),
    }
}

under_a_lease!(c20, new_kind_waits);
