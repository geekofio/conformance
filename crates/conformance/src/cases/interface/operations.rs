//! Every operation under `/v0/steward`, and what it is to be refused with.

use hyper::Method;
use serde_json::{Value, json};

use crate::call::{Response, object};
use crate::cases::api::{COULD_NOT_JUDGE, Said, fresh, segment};
use crate::cases::statuses;
use crate::context::{Client, Context};
use crate::credentials::Secret;
use crate::model::Stop;

/// What the operations that name something are asked about.
pub(super) struct Targets {
    pub(super) agent: String,
    pub(super) request: String,
    pub(super) digest: String,
    pub(super) period_seconds: u64,
    pub(super) cap_micros: u64,
    pub(super) expires_at: String,
}

impl Targets {
    /// Of things that are not there, for a request that is to be refused whatever it names.
    pub(super) fn absent(
        context: &Context<'_>,
        period_seconds: u64,
        expires_at: &str,
    ) -> Result<Self, Stop> {
        Ok(Targets {
            agent: fresh(context, "agent")?,
            request: fresh(context, "request")?,
            digest: "0".repeat(64),
            period_seconds,
            cap_micros: 99_000_000,
            expires_at: expires_at.to_owned(),
        })
    }
}

pub(super) struct Operation {
    pub(super) name: &'static str,
    method: Method,
    path: String,
    body: Option<Value>,
}

pub(super) fn steward(context: &Context<'_>, targets: &Targets) -> Result<Vec<Operation>, Stop> {
    let agent = format!("agents/{}", segment(&targets.agent));
    let request = format!("requests/{}", segment(&targets.request));
    let (get, post, put) = (Method::GET, Method::POST, Method::PUT);
    let root = json!({
        "id": fresh(context, "root")?,
        "kind": {"name": fresh(context, "kind")?, "actions": ["readTask"]},
        "expiresAt": targets.expires_at,
    });
    let operation = |name, method: &Method, path: String, body| Operation {
        name,
        method: method.clone(),
        path: format!("/v0/steward/{path}"),
        body,
    };
    Ok(vec![
        operation("readInstance", &get, "instance".into(), None),
        operation("readLease", &get, "lease".into(), None),
        operation(
            "checkIn",
            &post,
            "lease/check-in".into(),
            Some(json!({"periodSeconds": targets.period_seconds})),
        ),
        operation("listRequests", &get, "requests".into(), None),
        operation("showRequest", &get, request.clone(), None),
        operation(
            "decide",
            &post,
            format!("{request}/decision"),
            Some(json!({"decision": "approve", "digest": targets.digest})),
        ),
        operation("listAgents", &get, "agents".into(), None),
        operation("createRootAgent", &post, "agents".into(), Some(root)),
        operation("readAgent", &get, agent.clone(), None),
        operation(
            "fundAgent",
            &post,
            format!("{agent}/funding"),
            Some(json!({"amountMicros": 1})),
        ),
        operation(
            "lowerAllowance",
            &post,
            format!("{agent}/allowance"),
            Some(json!({"budgetMicros": 0})),
        ),
        operation(
            "issueCredential",
            &post,
            format!("{agent}/credential"),
            None,
        ),
        operation("retireAgent", &post, format!("{agent}/retirement"), None),
        operation("readSpendingCap", &get, "spending-cap".into(), None),
        operation(
            "setSpendingCap",
            &put,
            "spending-cap".into(),
            Some(json!({"capMicros": targets.cap_micros})),
        ),
        operation(
            "listForbiddenAttempts",
            &get,
            "forbidden-attempts".into(),
            None,
        ),
        operation("readAuditHead", &get, "audit/head".into(), None),
        operation(
            "verifyAuditLog",
            &post,
            "audit/verify".into(),
            Some(json!({})),
        ),
        operation("listAuditEntries", &get, "audit/entries".into(), None),
        operation("readAuditEntry", &get, "audit/entries/1".into(), None),
        // Last, so that a gateway that carries them out has answered the rest first.
        operation(
            "resume",
            &post,
            "resume".into(),
            Some(json!({"stopId": fresh(context, "stop")?, "reason": "conformance suite"})),
        ),
        operation("stop", &post, "stop".into(), None),
    ])
}

/// The request as the interface has it, with the token if one is given.
pub(super) async fn send<'c>(
    context: &Context<'_>,
    client: Client<'c, '_>,
    operation: &Operation,
    token: Option<&Secret>,
) -> Result<Response<'c>, Stop> {
    let mut call = client.request(operation.method.clone(), &operation.path);
    // Its answer is a token, should a gateway give one here.
    call = match operation.name {
        "issueCredential" => call.secret_fields(&["/token"]),
        _ => call.no_secrets(),
    };
    let keyless = ["stop", "verifyAuditLog"].contains(&operation.name);
    if operation.method != Method::GET && !keyless {
        call = call.idempotency_key(&context.idempotency_key()?);
    }
    if let Some(token) = token {
        call = call.bearer(token);
    }
    if let Some(body) = &operation.body {
        call = call.json(body);
    }
    call.send().await
}

/// The reason, if the answer is a refusal.
fn reason_of(response: &Response<'_>) -> Option<String> {
    object::<Said>(response.body())
        .filter(|said| said.outcome == "refused")
        .and_then(|said| said.reason)
}

pub(super) fn refused_with(response: &Response<'_>, status: u16, reason: &str) -> bool {
    response.status == status && reason_of(response).as_deref() == Some(reason)
}

/// Fails unless the answer is a refusal with this status and reason. A gateway that says it
/// could not decide is not judged.
pub(super) fn expect_refused(
    response: &Response<'_>,
    status: u16,
    reason: &str,
    what: &str,
) -> Result<(), Stop> {
    if refused_with(response, status, reason) {
        return Ok(());
    }
    let given = reason_of(response);
    let given = given.as_deref();
    if given.is_some_and(|given| COULD_NOT_JUDGE.contains(&given)) {
        return Err(response.error(format!("{what} was not judged by the gateway")));
    }
    // Only what the interface names is repeated.
    let answered = match given.filter(|r| statuses::of_call("refused", Some(r)).is_some()) {
        Some(given) => format!("{} `{given}`", response.status),
        None => response.status.to_string(),
    };
    Err(response.fail(format!(
        "{what} was to be refused with {status} `{reason}`, and was answered {answered}"
    )))
}
