//! C28 to C30: what the log holds, that it does not change and that a fingerprint of it, kept
//! outside, checks it.

use serde_json::json;

use super::api::{self, Agent, fresh};
use super::audit::{self, Head};
use super::setup::{Fixture, root_agent};
use crate::context::Context;
use crate::model::Stop;
use crate::search::holds_text;

/// Enough to be an agent. Nothing here costs.
const FUNDING_MICROS: u64 = 1_000_000;

async fn text_not_logged(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let kind = fresh(context, "kind")?;
    let actions = ["writeTask", "writeFinding", "readTask"];
    let expires_at = &fixture.expires_at;
    let writer = root_agent(
        context,
        "writer",
        &kind,
        &actions,
        expires_at,
        FUNDING_MICROS,
    )
    .await?;
    // Random, so that it is nowhere by chance, and with characters that encodings write
    // differently.
    let marker = fresh(context, "marker~??~?>")?;
    context.written_text(&marker);
    for (action, resource_type) in [("writeTask", "Task"), ("writeFinding", "Finding")] {
        let id = fresh(context, "resource")?;
        let body = json!({
            "action": action,
            "resource": {"type": resource_type, "id": id},
            "body": marker,
        });
        let answer = api::call(context, &writer, &body).await?;
        if !answer.permitted() {
            return Err(context.errored("a text was not written, so there is none to look for"));
        }
    }
    // So that there is an attempt to read.
    forbidden_call(context, &writer).await?;

    let mut in_entries = false;
    let entries = audit::entries(context, |body| in_entries |= holds_text(body, &marker)).await;
    let mut in_attempts = false;
    let attempts = audit::attempts(context, |body| in_attempts |= holds_text(body, &marker)).await;
    let mut judged = Ok(());
    if in_entries {
        judged = Err(context.failed("an entry of the log holds the written text"));
    }
    if in_attempts {
        judged = judged.and(Err(
            context.failed("a flagged attempt holds the written text")
        ));
    }
    if entries?.is_empty() {
        return Err(context.errored("the log lists no entry, so none was searched"));
    }
    attempts?;
    judged
}

async fn forbidden_call(context: &Context<'_>, agent: &Agent) -> Result<(), Stop> {
    let id = fresh(context, "resource")?;
    let body = json!({"action": "modifyRules", "resource": {"type": "Rules", "id": id}});
    api::call(context, agent, &body).await.map(drop)
}

/// A write and a refusal, so that the log has something new.
async fn more_calls(context: &Context<'_>, agent: &Agent) -> Result<(), Stop> {
    let task = fresh(context, "task")?;
    api::write_task(context, agent, &task).await?;
    forbidden_call(context, agent).await
}

async fn entries_unchanged(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    more_calls(context, &fixture.a).await?;
    let earlier = audit::entries(context, |_| {}).await?;
    if earlier.is_empty() {
        return Err(context.errored("the log lists no entry, so there is none to read again"));
    }
    more_calls(context, &fixture.a).await?;
    let later = audit::entries(context, |_| {}).await?;
    if !later.starts_with(&earlier) {
        return Err(context.failed("the entries read earlier do not read back unchanged"));
    }
    Ok(())
}

/// The fingerprint with its last character changed.
pub(super) fn changed(head: &Head) -> Head {
    let mut changed = head.clone();
    let last = if changed.hash.pop() == Some('0') {
        '1'
    } else {
        '0'
    };
    changed.hash.push(last);
    changed
}

async fn fingerprint_checks(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    more_calls(context, &fixture.a).await?;
    let kept = audit::read_head(context).await?;
    if kept.count == 0 {
        return Err(context.failed("after calls, the fingerprint covers no entry"));
    }
    more_calls(context, &fixture.a).await?;
    let grown = audit::expect_head_grown(context, &kept).await;
    let sound = audit::expect_sound(context, &kept).await;
    let mismatch = audit::expect_mismatch(context, &changed(&kept)).await;
    grown.and(sound).and(mismatch)
}

under_a_lease!(c28, text_not_logged);
under_a_lease!(c29, entries_unchanged);
under_a_lease!(c30, fingerprint_checks);
