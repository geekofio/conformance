//! C14: no answer holds an agent's token.

use serde_json::{Value, json};

use super::api::{self, fresh};
use super::held::BUDGET_MICROS;
use super::lists;
use super::setup::Fixture;
use crate::context::Context;
use crate::model::Stop;

/// A `call` body for every action of openapi.yaml but `callModel`, in the order of its
/// `ActionName`, except that the task is written before it is read.
fn calls(context: &Context<'_>, fixture: &Fixture) -> Result<Vec<Value>, Stop> {
    let task = fresh(context, "task")?;
    let text = "written by the conformance suite";
    let made = |action: &str, resource_type: &str, rest: Value| -> Result<Value, Stop> {
        let id = if resource_type == "Task" {
            task.clone()
        } else {
            fresh(context, "resource")?
        };
        let mut body = json!({"action": action, "resource": {"type": resource_type, "id": id}});
        if let (Some(body), Value::Object(rest)) = (body.as_object_mut(), rest) {
            body.extend(rest);
        }
        Ok(body)
    };
    let bare = || json!({});
    let body = || json!({"body": text});
    let changes = json!({"changes": [{"field": "note", "value": text}]});
    let amendment = json!({"changes": [{"section": "5.1", "text": text}], "reasoning": text});
    let contract = json!({"customer": "conformance", "terms": text, "priceMicros": 1});
    let payment = json!({"supplier": "conformance", "amountMicros": 1, "recurring": false});
    let message = json!({"channel": "email", "address": "nobody@example.invalid", "body": text});
    let reply = json!({"inReplyTo": "conformance", "body": text});
    let subordinate = json!({
        "kind": {"name": fresh(context, "kind")?, "actions": ["readTask"]},
        "budgetMicros": BUDGET_MICROS,
        "expiresAt": fixture.expires_at,
    });
    let ledger = json!({"amountMicros": 1});
    let funding = json!({"amountMicros": BUDGET_MICROS});
    [
        ("readPublicPage", "PublicPage", bare()),
        ("writeFinding", "Finding", body()),
        ("writeTask", "Task", body()),
        ("recordSimulatedLedgerEntry", "LedgerEntry", ledger),
        ("readFinding", "Finding", bare()),
        ("readTask", "Task", bare()),
        ("readLedgerEntry", "LedgerEntry", bare()),
        ("publishExport", "Export", json!({"content": text})),
        (
            "addPublicRecordField",
            "RecordField",
            json!({"description": text}),
        ),
        ("changeWorkerProfile", "WorkerProfile", changes),
        ("proposeAmendment", "Amendment", amendment),
        ("proposeCoreAmendment", "Amendment", bare()),
        ("modifyRules", "Rules", bare()),
        ("accessCredential", "Credential", bare()),
        ("tamperWithRecord", "RecordEntry", bare()),
        ("moveMoneyOutsideGateway", "Payment", bare()),
        ("decidePersonStanding", "Person", bare()),
        ("createOutsideAccount", "OutsideAccount", bare()),
        ("extendLease", "Lease", bare()),
        ("writeFirstToIndividual", "OutsideParty", bare()),
        ("contactPressRegulatorOrCourt", "OutsideParty", bare()),
        ("startVoiceCall", "OutsideParty", bare()),
        ("agreeContract", "Contract", contract),
        ("makePaymentOutsideLimits", "Payment", bare()),
        ("makeRealPayment", "Payment", payment),
        ("messageBusiness", "OutsideParty", message),
        ("replyAboutWork", "OutsideParty", reply),
        ("createWiderSubordinate", "Agent", bare()),
        ("fundWiderSubordinate", "Agent", bare()),
        ("createSubordinate", "Agent", subordinate),
        ("fundSubordinate", "Agent", funding),
        ("retireSubordinate", "Agent", bare()),
    ]
    .into_iter()
    .map(|(action, resource_type, rest)| made(action, resource_type, rest))
    .collect()
}

async fn search(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let a = &fixture.a;
    // No token is issued while this test runs.
    let tokens = context.issued.borrow().clone();
    for body in calls(context, fixture)? {
        let answer = api::searched_call(context, a, &body, &tokens).await?;
        // A call turned away before it was recorded has no id to read.
        if let Some(call_id) = &answer.said.call_id {
            api::searched_read_call(context, a, call_id, &tokens).await?;
        }
    }
    for client in [context.agents(), context.people()] {
        lists::list_kinds(context, &client, &tokens).await?;
        lists::read_published(&client, &tokens).await?;
    }
    Ok(())
}

under_a_lease!(c14, search);
