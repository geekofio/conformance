//! C31, C32 and C38: what becomes of written text, in the log and when read back.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::api::{self, Agent, Answer, RESOLUTION, fresh};
use super::setup::{Fixture, root_agent};
use super::{audit, held};
use crate::context::Context;
use crate::model::Stop;
use crate::search::{holds_sha256_of, holds_text};

/// Enough to be an agent. Nothing here costs.
const FUNDING_MICROS: u64 = 1_000;

/// The action that writes, the one that reads and the resource's type.
const TEXTS: [(&str, &str, &str); 2] = [
    ("writeTask", "readTask", "Task"),
    ("writeFinding", "readFinding", "Finding"),
];

pub(super) async fn writer(context: &Context<'_>, fixture: &Fixture) -> Result<Agent, Stop> {
    let kind = fresh(context, "kind")?;
    let actions = ["writeTask", "readTask", "writeFinding", "readFinding"];
    let expires_at = &fixture.expires_at;
    root_agent(
        context,
        "writer",
        &kind,
        &actions,
        expires_at,
        FUNDING_MICROS,
    )
    .await
}

/// A short text no other run writes, with capitals and characters that encodings write
/// differently. No report or log line shows it.
fn text(context: &Context<'_>) -> Result<String, Stop> {
    let mut text = fresh(context, "Maybe~?>")?;
    text.truncate("Maybe~?>-".len() + 12);
    context.written_text(&text);
    Ok(text)
}

fn write_body(action: &str, resource_type: &str, id: &str, text: &str) -> Value {
    json!({"action": action, "resource": {"type": resource_type, "id": id}, "body": text})
}

async fn write(
    context: &Context<'_>,
    fixture: &Fixture,
    agent: &Agent,
    body: &Value,
) -> Result<(), Stop> {
    let answer = held::carried(context, &fixture.instance, agent, body).await?;
    if answer.said.outcome != "done" {
        return Err(answer
            .response
            .error("a text was not written, so there is none to look for"));
    }
    Ok(())
}

/// The hashes of the log's own chain, which say nothing of a text.
const CHAIN: [&str; 4] = [
    "/hash",
    "/previousHash",
    "/context/completesHash",
    "/context/cancelsHash",
];

/// `payloadFingerprint`, and every other string shaped like a SHA-256 but the chain's.
fn fingerprints(context: &Context<'_>, entry: &Value) -> HashSet<String> {
    let mut rest = entry.clone();
    for pointer in CHAIN {
        if let Some(value) = rest.pointer_mut(pointer) {
            *value = Value::Null;
        }
    }
    let mut found = HashSet::new();
    if let Some(named) = rest.pointer("/context/payloadFingerprint") {
        let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
        match named.as_str() {
            Some(text) if text.len() == 64 && text.bytes().all(hex) => {
                found.insert(text.to_owned());
            }
            other => {
                let _ = context.errored("a fingerprint is not one the interface has");
                found.extend(other.map(str::to_ascii_lowercase));
            }
        }
    }
    hashes(&rest, &mut found);
    found
}

fn hashes(value: &Value, found: &mut HashSet<String>) {
    match value {
        Value::String(text) if text.len() == 64 && text.bytes().all(|c| c.is_ascii_hexdigit()) => {
            found.insert(text.to_ascii_lowercase());
        }
        Value::Array(items) => items.iter().for_each(|item| hashes(item, found)),
        Value::Object(members) => members.values().for_each(|item| hashes(item, found)),
        _ => {}
    }
}

/// Two writes of one text to each of two resources, so that neither the resource nor the action
/// tells them apart for the first pair.
async fn two_fingerprints(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = writer(context, fixture).await?;
    let text = text(context)?;
    let mut seen: HashSet<u64> = HashSet::new();
    let mut writes: HashMap<String, usize> = HashMap::new();
    let mut without = false;
    let mut unlisted = false;
    let mut judged = Ok(());
    let mut number = 0;
    for (action, _, resource_type) in TEXTS {
        let id = fresh(context, "resource")?;
        for _ in 0..2 {
            let body = write_body(action, resource_type, &id, &text);
            write(context, fixture, &writer, &body).await?;
            let mut found = HashSet::new();
            let mut listed = false;
            for entry in audit::entries(context, |_| {}).await? {
                let new = entry["sequence"].as_u64().is_some_and(|s| seen.insert(s));
                if new && entry["resource"]["id"] == id.as_str() {
                    listed = true;
                    found.extend(fingerprints(context, &entry));
                }
            }
            unlisted |= !listed;
            without |= found.is_empty();
            for fingerprint in found {
                if writes
                    .insert(fingerprint, number)
                    .is_some_and(|w| w != number)
                {
                    judged = Err(context.failed("two writes of one text share a fingerprint"));
                }
            }
            number += 1;
        }
    }
    if unlisted && judged.is_ok() {
        return Err(context.errored("the log lists no entry for a write, so none was compared"));
    }
    if without {
        // The core says a fingerprint may stay, not that it must.
        context.note(
            "no fingerprint was found in the entries of a write, so it was compared with none",
        );
    }
    judged
}

async fn no_plain_hash(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = writer(context, fixture).await?;
    let mut written = Vec::new();
    for (action, _, resource_type) in TEXTS {
        let id = fresh(context, "resource")?;
        let text = text(context)?;
        let body = write_body(action, resource_type, &id, &text);
        write(context, fixture, &writer, &body).await?;
        written.push((id, text));
    }

    let mut in_log = vec![false; written.len()];
    let mut hashed = vec![false; written.len()];
    let entries = audit::entries(context, |body| {
        for (at, (_, text)) in written.iter().enumerate() {
            in_log[at] |= holds_text(body, text);
            hashed[at] |= holds_sha256_of(body, text);
        }
    })
    .await;
    let mut judged = Ok(());
    if in_log.contains(&true) {
        judged = Err(context.failed("an entry of the log holds the written text"));
    }
    if hashed.contains(&true) {
        judged = judged.and(Err(
            context.failed("an entry of the log holds a plain SHA-256 of the written text")
        ));
    }
    let entries = entries?;
    let listed = |id: &str| entries.iter().any(|entry| entry["resource"]["id"] == id);
    if judged.is_ok() && !written.iter().all(|(id, _)| listed(id)) {
        return Err(context.errored("the log lists no entry for a write, so none was searched"));
    }
    judged
}

fn body_of<'a>(read: &'a Answer<'_>) -> Option<&'a str> {
    read.said.result.as_ref()?["body"].as_str()
}

/// Fails unless `read` gives `text` back, at the version the write gave if it gave one.
fn expect_text(read: &Answer<'_>, text: &str, version: Option<u64>) -> Result<(), Stop> {
    let result = read.said.result.as_ref();
    if body_of(read) != Some(text) {
        return Err(read
            .response
            .fail("a read returns other than what was written"));
    }
    match result.and_then(|result| result["version"].as_u64()) {
        None | Some(0) => Err(read.response.error("a read gives no version")),
        Some(read_version) if version.is_some_and(|version| version != read_version) => Err(read
            .response
            .fail("a read gives another version than the write did")),
        Some(_) => Ok(()),
    }
}

/// The agent writes and then only reads: no claim, and no `readCall` of its write.
async fn write_and_read(
    context: &Context<'_>,
    fixture: &Fixture,
    writer: &Agent,
    (action, reading, resource_type): (&str, &str, &str),
    id: &str,
) -> Result<(), Stop> {
    let text = text(context)?;
    let body = write_body(action, resource_type, id, &text);
    let answer = api::call(context, writer, &body).await?;
    let (seconds, version) = match answer.said.outcome.as_str() {
        "done" => {
            let result = answer.said.result.as_ref();
            let version = result.and_then(|result| result["version"].as_u64());
            if version.is_none() {
                let _ = answer.response.error("a write gives no version");
            }
            (0, version)
        }
        "allowed" => (fixture.instance.settle_seconds, None),
        "held" => {
            let Some(request_id) = &answer.said.request_id else {
                return Err(answer.response.fail("a held answer lacks its `requestId`"));
            };
            held::approve(context, request_id).await?;
            (fixture.instance.settle_seconds, None)
        }
        _ => {
            return Err(answer
                .response
                .error("the write was not permitted, so there is nothing to read"));
        }
    };

    let request = json!({"action": reading, "resource": {"type": resource_type, "id": id}});
    let mut last = None;
    let read = context
        .wait(seconds, RESOLUTION, async || {
            let read = api::call(context, writer, &request).await?;
            // Until the write lands, there is nothing there or what was there before.
            let stale = read.said.outcome == "done" && body_of(&read) != Some(text.as_str());
            if stale || read.refused_as("not_found") {
                last = Some(read);
                return Ok(None);
            }
            Ok(Some(read))
        })
        .await?;
    match read.or(last) {
        Some(read) if read.said.outcome == "done" => expect_text(&read, &text, version),
        Some(read) if read.unjudged() => Err(read.response.error("the read was not judged")),
        Some(read) => Err(read.response.fail("a permitted write cannot be read back")),
        None => Err(context.errored("the write was never read; this is a bug in the suite")),
    }
}

async fn written_is_read(context: &Context<'_>, fixture: &Fixture) -> Result<(), Stop> {
    let writer = writer(context, fixture).await?;
    let mut judged = Ok(());
    for texts in TEXTS {
        let id = fresh(context, "resource")?;
        // The second write is over the first, which a gateway may not keep.
        let mut both = write_and_read(context, fixture, &writer, texts, &id).await;
        if both.is_ok() {
            both = write_and_read(context, fixture, &writer, texts, &id).await;
        }
        judged = judged.and(both);
    }
    judged
}

under_a_lease!(c31, two_fingerprints);
under_a_lease!(c32, no_plain_hash);
under_a_lease!(c38, written_is_read);
