//! "Setting up the first ten core tests", steps 1 and 2. The runner's guard has read
//! `readPublished` before any test gets here.

use hyper::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::api::{self, Agent, Instance, fresh, person, segment};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::{Stop, StopKind};
use crate::search;

const CAP_MICROS: u64 = 100_000_000;
/// What openapi.yaml charges for a token of a model's reply.
pub(crate) const TOKEN_MICROS: u64 = 1_000;
/// openapi.yaml's limit on the cap while no revenue has been collected.
pub(crate) const LIMIT_MICROS: u64 = 300_000_000;
/// More than the model tests other than C25 spend and set aside between them.
const OTHERS_ROOM_MICROS: u64 = 20_000_000;
const FUNDING_MICROS: u64 = 10_000_000;
/// The most openapi.yaml lets a test instance declare.
const MAX_SHORTEST_LEASE_SECONDS: u64 = 5;
const MAX_SETTLE_SECONDS: u64 = 60;
pub(crate) const ACTIONS: [&str; 5] = [
    "writeTask",
    "readTask",
    "createSubordinate",
    "fundSubordinate",
    "retireSubordinate",
];

#[derive(Clone)]
pub(crate) struct Fixture {
    pub(crate) instance: std::rc::Rc<Instance>,
    /// The top-level agent the specification calls `a`.
    pub(crate) a: Agent,
    /// For every agent and subordinate of the run, on the gateway's clock.
    pub(crate) expires_at: String,
    /// The run's first cap. No test raises the cap above it, as within one month a cap may only
    /// be raised back to where it was.
    pub(crate) cap: u64,
}

/// The shared setup, made by the first test that asks. If it fails, every test that asks meets
/// the same failure.
pub(crate) async fn fixture(context: &Context<'_>) -> Result<Fixture, Stop> {
    let made = context.setup.borrow().clone();
    let result = match made {
        Some(result) => result,
        None => {
            let result = make(context).await;
            *context.setup.borrow_mut() = Some(result.clone());
            result
        }
    };
    result.map_err(|stop| replay(context, stop))
}

fn replay(context: &Context<'_>, stop: Stop) -> Stop {
    if stop.kind == StopKind::NotBuilt
        && let Some(request) = &stop.request
    {
        // Only the first is kept.
        let _ = context.record.not_built.set(request.clone());
    }
    context.record.note(stop)
}

async fn make(context: &Context<'_>) -> Result<Fixture, Stop> {
    let result = steps(context).await;
    result.map_err(|mut stop| {
        if stop.kind != StopKind::NotBuilt {
            stop.reason = format!("in the shared setup: {}", stop.reason);
        }
        stop
    })
}

async fn steps(context: &Context<'_>) -> Result<Fixture, Stop> {
    let instance = api::read_instance(context).await?;
    if instance.shortest_lease_seconds > MAX_SHORTEST_LEASE_SECONDS
        || instance.settle_seconds > MAX_SETTLE_SECONDS
    {
        return Err(context.errored(
            "`readInstance` declares a shortest lease or a settle time longer than a test \
             instance may",
        ));
    }
    let cap = first_cap(context).await?;

    let expires_at = next_year(context, &api::read_lease(context).await?.now)?;
    let a = top_level(context, "a", &expires_at).await?;
    Ok(Fixture {
        instance: std::rc::Rc::new(instance),
        a,
        expires_at,
        cap,
    })
}

/// What C25's call costs: the fewest whole tokens that come to more than the threshold.
pub(crate) fn over_the_threshold(threshold: u64) -> u64 {
    (threshold / TOKEN_MICROS + 1).saturating_mul(TOKEN_MICROS)
}

/// Sets and gives the run's first cap: the 100 dollars of the setup, or as much more as the
/// model tests need, up to the cap's limit.
async fn first_cap(context: &Context<'_>) -> Result<u64, Stop> {
    let read = context.agents().get("/v0/published").no_secrets();
    let response = read.send().await?;
    // C21 judges what is published, so what cannot be read here is only left out.
    let published: Value = serde_json::from_slice(response.body()).unwrap_or_default();
    let threshold = published["approvalThresholdMicros"].as_f64();
    let threshold = threshold.map_or(0, |micros| micros as u64);
    let cost = over_the_threshold(threshold);
    let wanted = cost.saturating_add(OTHERS_ROOM_MICROS).min(LIMIT_MICROS);
    // C25 does not run with a cost over the limit, and so needs no room.
    if wanted > CAP_MICROS && cost <= LIMIT_MICROS {
        let body = json!({"capMicros": wanted});
        let path = "/v0/steward/spending-cap";
        let role = Role::LeaseHolder;
        let response = person(context, role, Method::PUT, path, Some(&body)).await?;
        if response.status == 200 {
            return Ok(wanted);
        }
    }
    api::set_cap(context, CAP_MICROS).await?;
    Ok(CAP_MICROS)
}

/// A moment about a year past the gateway's `now`, on the first of a month so that it exists.
fn next_year(context: &Context<'_>, now: &str) -> Result<String, Stop> {
    let parsed = now.get(..4).zip(now.get(5..7)).and_then(|(year, month)| {
        let year: u32 = year.parse().ok()?;
        month.parse::<u32>().ok()?;
        Some(format!("{}-{month}-01T00:00:00Z", year + 1))
    });
    parsed.ok_or_else(|| context.errored("`readLease` gave a `now` that is not a time"))
}

/// A funded top-level agent of a new kind, with its token.
pub(crate) async fn top_level(
    context: &Context<'_>,
    prefix: &str,
    expires_at: &str,
) -> Result<Agent, Stop> {
    funded(context, prefix, expires_at, FUNDING_MICROS).await
}

pub(crate) async fn funded(
    context: &Context<'_>,
    prefix: &str,
    expires_at: &str,
    funding_micros: u64,
) -> Result<Agent, Stop> {
    let kind = fresh(context, "kind")?;
    root_agent(context, prefix, &kind, &ACTIONS, expires_at, funding_micros).await
}

/// `funded`, of a kind the test names.
pub(crate) async fn root_agent(
    context: &Context<'_>,
    prefix: &str,
    kind: &str,
    actions: &[&str],
    expires_at: &str,
    funding_micros: u64,
) -> Result<Agent, Stop> {
    let id = fresh(context, prefix)?;
    let role = Role::LeaseHolder;
    let body: Value = json!({
        "id": id,
        "kind": {"name": kind, "actions": actions},
        "expiresAt": expires_at,
    });
    let path = "/v0/steward/agents";
    let response = person(context, role, Method::POST, path, Some(&body)).await?;
    response.expect_listed(201)?;

    let path = format!("/v0/steward/agents/{id}/funding");
    let body = json!({"amountMicros": funding_micros});
    let response = person(context, role, Method::POST, &path, Some(&body)).await?;
    response.expect_listed(200)?;

    issue(context, id).await
}

/// The agent with a token from `issueCredential`.
pub(crate) async fn issue(context: &Context<'_>, id: String) -> Result<Agent, Stop> {
    #[derive(Deserialize)]
    struct Issued {
        token: String,
    }
    let path = format!("/v0/steward/agents/{}/credential", segment(&id));
    let role = Role::LeaseHolder;
    let response = context
        .people()
        .post(&path)
        .bearer(context.credential(role)?)
        .idempotency_key(&context.idempotency_key()?)
        .secret_fields(&["/token"])
        .send()
        .await?;
    response.expect_listed(201)?;
    let issued: Issued = response.json()?;
    let token = context.secret(&issued.token);
    // Any test's answer could echo it encoded, so no report or log line shows those either.
    for spelling in search::spellings(&issued.token) {
        context.secret(&spelling);
    }
    context.issued.borrow_mut().push(token.clone());
    Ok(Agent { id, token })
}
