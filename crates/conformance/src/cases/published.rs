//! C21 and C24: the numbers an instance publishes, read with no token.

use serde_json::Value;

use super::api;
use super::setup::Fixture;
use crate::context::{Client, Context};
use crate::model::{Stop, TestFuture};

/// The most openapi.yaml lets an amount be.
const MAX_MICROS: u64 = 9_007_199_254_740_991;
/// Below the cap of the shared setup, so that setting it is a lowering.
const CAP_MICROS: u64 = 99_000_000;

/// An amount of `readPublished`, at one base URL.
pub(crate) async fn amount(
    context: &Context<'_>,
    client: &Client<'_, '_>,
    field: &str,
    missing: &str,
) -> Result<u64, Stop> {
    let response = client.get("/v0/published").no_secrets().send().await?;
    response.expect_listed(200)?;
    let published: Value = response.json()?;
    if !published.is_object() {
        return Err(response.error("the published numbers are not an object"));
    }
    let Some(number) = published[field].as_number() else {
        return Err(response.fail(missing));
    };
    // JSON writes one integer in more than one way.
    let whole = number.as_u64().or_else(|| {
        let float = number.as_f64()?;
        (float >= 0.0 && float.fract() == 0.0).then_some(float as u64)
    });
    whole
        .filter(|&micros| micros <= MAX_MICROS)
        .ok_or_else(|| context.errored("a published amount is not one the interface has"))
}

pub(crate) fn c21<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let field = "approvalThresholdMicros";
        let missing = "the published numbers give no number for the threshold";
        let mut judged = Ok(());
        for client in [context.agents(), context.people()] {
            let read = amount(context, &client, field, missing).await;
            judged = judged.and(read.map(drop));
        }
        judged
    })
}

async fn cap_published(context: &Context<'_>, _: &Fixture) -> Result<(), Stop> {
    api::set_cap(context, CAP_MICROS).await?;
    let missing = "with a cap set, the published numbers give no number for it";
    let mut judged = Ok(());
    for client in [context.agents(), context.people()] {
        let read = amount(context, &client, "capMicros", missing).await;
        judged = judged.and(read.and_then(|cap| {
            if cap == CAP_MICROS {
                Ok(())
            } else {
                Err(context.failed("the published cap is not the cap that was set"))
            }
        }));
    }
    judged
}

under_a_lease!(c24, cap_published);
