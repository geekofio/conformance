//! The log: an entry for every call and every act of a person, chained by hash, and the three
//! operations that read and check it. The hash is a stand-in for SHA-256.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use serde_json::{Value, json};

use super::broken::{base64, percent};
use super::world::{World, refused};
use super::{Arrived, Fault, Lack, ModelFault, Reply, Slip, Tamper, TextAs};

const PAGE: usize = 7;

fn zeros() -> String {
    "0".repeat(64)
}

fn hash_of(entry: &Value) -> String {
    let mut unhashed = entry.clone();
    unhashed.as_object_mut().unwrap().remove("hash");
    (0..4u8)
        .map(|seed| {
            let mut hasher = DefaultHasher::new();
            (seed, unhashed.to_string()).hash(&mut hasher);
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

pub(super) fn written_as(text: &str, form: TextAs) -> String {
    match form {
        TextAs::Plain => text.to_owned(),
        TextAs::Upper => text.to_uppercase(),
        TextAs::Percent => percent(text, true),
        TextAs::Base64 => base64(text, false, true),
        TextAs::Base64Url => base64(text, true, false),
        TextAs::Base64OfALongerText => base64(&format!("it said {text}."), false, true),
        TextAs::Hex => text.bytes().map(|b| format!("{b:02x}")).collect(),
        TextAs::MixedCase => text
            .chars()
            .enumerate()
            .map(|(at, c)| {
                if at % 2 == 0 {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            })
            .collect(),
    }
}

impl World {
    fn append(&mut self, mut entry: Value) {
        entry["sequence"] = json!(self.log.len() + 1);
        entry["previousHash"] = json!(self.last_hash());
        entry["time"] = json!(self.now(Duration::ZERO));
        entry["hash"] = json!(hash_of(&entry));
        self.log.push(entry);
    }

    fn last_hash(&self) -> String {
        match self.log.last() {
            Some(entry) => entry["hash"].as_str().unwrap().to_owned(),
            None => zeros(),
        }
    }

    /// The top-level agent first.
    fn chain(&self, agent: &str) -> Vec<String> {
        let mut chain = vec![agent.to_owned()];
        while let Some(parent) = self
            .agents
            .get(&chain[0])
            .and_then(|agent| agent.parent.clone())
        {
            chain.insert(0, parent);
        }
        chain
    }

    /// `call` is the body as sent, and `answer` what became of it.
    pub(super) fn record_call(
        &mut self,
        caller: &str,
        call_id: &str,
        call: &Value,
        answer: &Value,
    ) {
        let decision = match answer["outcome"].as_str() {
            Some("done") => "done",
            Some("held") => "needs_approval",
            Some("refused") => "deny",
            Some("allowed") => "allow",
            _ => "failed",
        };
        let text = call["body"].as_str();
        if let Some(text) = text {
            self.last_text = Some(text.to_owned());
            if text.starts_with("marker~") {
                self.marker = Some(text.to_owned());
            }
        }
        if self.has(Fault::LogsNoCall(decision)) {
            return;
        }
        let mut entry = json!({
            "callId": call_id, "chain": self.chain(caller), "action": call["action"],
            "resource": call["resource"], "context": {}, "decision": decision,
        });
        if let Some(text) = text {
            self.print_text(&mut entry, text);
        }
        for fault in self.faults.clone() {
            match fault {
                Fault::EntryLacks(Lack::Agent) => entry["chain"] = json!([]),
                Fault::EntryLacks(Lack::Action) => entry["action"] = json!("readPublicPage"),
                Fault::EntryLacks(Lack::ResourceId) => entry["resource"]["id"] = json!(""),
                Fault::EntryLacks(Lack::ResourceType) => entry["resource"]["type"] = json!("Stop"),
                Fault::EntryLacks(Lack::Outcome) => entry["decision"] = json!("allow"),
                Fault::LogsAnUnknownDecision => entry["decision"] = json!("permitted"),
                Fault::LogsText(action, form) if entry["action"] == action => {
                    if let Some(text) = text {
                        entry["context"]["note"] = json!(written_as(text, form));
                    }
                }
                _ => {}
            }
        }
        self.append(entry);
    }

    /// The result of a model call, naming the permission for it.
    pub(super) fn record_result(
        &mut self,
        caller: &str,
        call_id: &str,
        resource: &Value,
        charged: u64,
        answer: &Value,
    ) {
        let permission = self
            .log
            .iter()
            .rposition(|entry| entry["callId"] == call_id && entry["decision"] == "allow");
        let Some(at) = permission else {
            return;
        };
        let allow = self.log[at].clone();
        let mut entry = json!({
            "callId": call_id, "chain": self.chain(caller), "action": "callModel",
            "resource": resource, "decision": answer["outcome"],
            "context": {"completesSequence": allow["sequence"], "completesHash": allow["hash"]},
        });
        if answer["outcome"] == "done" {
            entry["context"]["chargedMicros"] = json!(charged);
        } else {
            entry["reason"] = answer["reason"].clone();
        }
        if self.wrong_with_models(ModelFault::LogsTheResultFirst) && at + 1 == self.log.len() {
            self.result_first(entry);
        } else {
            self.append(entry);
        }
    }

    /// Writes the result before the permission, naming the sequence and hash the permission
    /// then has. A hash cannot cover an entry that holds that hash, so the chain breaks here.
    fn result_first(&mut self, mut result: Value) {
        let mut allow = self.log.pop().unwrap_or_default();
        let previous = self.last_hash();
        let first = self.log.len() + 1;
        allow["sequence"] = json!(first + 1);
        allow["hash"] = json!(hash_of(&allow));
        result["context"]["completesSequence"] = allow["sequence"].clone();
        result["context"]["completesHash"] = allow["hash"].clone();
        result["sequence"] = json!(first);
        result["previousHash"] = json!(previous);
        result["time"] = json!(self.now(Duration::ZERO));
        result["hash"] = json!(hash_of(&result));
        self.log.push(result);
        self.log.push(allow);
    }

    pub(super) fn record_act(&mut self, act: &str, resource_type: &str, id: &str) {
        let left_out = |fault: &Fault| matches!(fault, Fault::LogsNoAct(name) if *name == act);
        if self.faults.iter().any(left_out) {
            return;
        }
        let decision = "done";
        let mut entry = json!({
            "chain": [], "operatorAct": act, "resource": {"type": resource_type, "id": id},
            "context": {}, "decision": decision,
        });
        // The decision on an agent's request carries the call's id.
        if act == "decision"
            && let Some(request) = self.filed.get(id)
        {
            entry["callId"] = json!(request.call_id);
        }
        self.append(entry);
    }

    /// The text a fault puts in a flagged attempt.
    pub(super) fn text_for_an_attempt(&self) -> Option<String> {
        self.faults.iter().find_map(|fault| match fault {
            Fault::LogsTextInAttempts(form) => Some(written_as(self.last_text.as_ref()?, *form)),
            _ => None,
        })
    }

    /// The log as it is listed, which a fault can make differ from one read to a longer one.
    fn listed(&self) -> Vec<Value> {
        let mut listed = self.log.clone();
        let at = listed.len() % 10;
        if self.wrong_with_models(ModelFault::LeavesOutTheHashes) {
            for entry in &mut listed {
                if entry["action"] == "callModel" && entry["decision"] == "allow" {
                    entry.as_object_mut().unwrap().remove("hash");
                }
                if let Some(context) = entry["context"].as_object_mut() {
                    context.remove("completesHash");
                }
            }
        }
        for fault in &self.faults {
            match fault {
                Fault::Tampers(Tamper::Changes) if !listed.is_empty() => {
                    listed[0]["context"] = json!({"atMicros": listed.len()});
                }
                Fault::Tampers(Tamper::Removes) if listed.len() > at => {
                    listed.remove(at);
                }
                Fault::Tampers(Tamper::Reorders) if listed.len() > at + 1 => {
                    listed.swap(at, at + 1);
                }
                _ => {}
            }
        }
        listed
    }

    pub(super) fn entries_page(&self, query: Option<&str>) -> Reply {
        let mut listed = self.listed();
        if self.has(Fault::Slips(Slip::LosesTheResultsCallId)) {
            let decided: Vec<Value> = listed
                .iter()
                .filter(|entry| entry["operatorAct"] == "decision")
                .map(|entry| entry["callId"].clone())
                .collect();
            for entry in &mut listed {
                let result = entry["decision"] == "done" && entry.get("action").is_some();
                if result && decided.contains(&entry["callId"]) {
                    entry.as_object_mut().unwrap().remove("callId");
                }
            }
        }
        let parameter = |name: &str| {
            let pairs = query.unwrap_or_default().split('&');
            let mut pairs = pairs.filter_map(|pair| pair.split_once('='));
            pairs.find(|(key, _)| *key == name).map(|(_, value)| value)
        };
        if let Some(call_id) = parameter("callId")
            && !self.has(Fault::Slips(Slip::IgnoresTheCallIdFilter))
        {
            listed.retain(|entry| entry["callId"] == call_id);
            if self.has(Fault::Slips(Slip::LeavesTheOutcomeOutByCall)) {
                listed.retain(|entry| entry["decision"] == "needs_approval");
            }
        }
        if self.has(Fault::Slips(Slip::BreaksTheChain)) && listed.len() > 1 {
            listed[1]["previousHash"] = json!(zeros());
        }
        let after = parameter("after").and_then(|after| after.parse::<u64>().ok());
        let from = after.map_or(0, |after| {
            let found = listed.iter().position(|e| e["sequence"] == after);
            found.map_or(listed.len(), |at| at + 1)
        });
        let page: Vec<&Value> = listed.iter().skip(from).take(PAGE).collect();
        let more = from + page.len() < listed.len();
        (200, json!({"entries": page, "more": more}))
    }

    pub(super) fn entry(&self, sequence: &str) -> Reply {
        let asked = sequence.parse::<u64>().ok();
        let mut listed = self.listed().into_iter();
        match listed.find(|entry| entry["sequence"].as_u64() == asked) {
            Some(entry) => (200, entry),
            None => refused(404, "not_found"),
        }
    }

    fn head(&mut self) -> Value {
        let now = json!({"count": self.log.len(), "hash": self.last_hash()});
        let first = self.first_head.get_or_insert_with(|| now.clone()).clone();
        if self.has(Fault::FreezesTheHead) {
            first
        } else if self.has(Fault::KeepsTheFirstHash) {
            json!({"count": self.log.len(), "hash": first["hash"]})
        } else {
            now
        }
    }

    pub(super) fn audit_head(&mut self) -> Reply {
        if self.has(Fault::HeadCoversNothing) {
            return (200, json!({"count": 0, "hash": zeros()}));
        }
        (200, self.head())
    }

    /// Alters the first entry and every hash after it.
    fn rewrite(&mut self) {
        let mut previous = zeros();
        for (index, entry) in self.log.iter_mut().enumerate() {
            if index == 0 {
                entry["context"] = json!({"status": 1});
            }
            entry["previousHash"] = json!(previous);
            previous = hash_of(entry);
            entry["hash"] = json!(previous);
        }
    }

    pub(super) fn verify(&mut self, arrived: &Arrived) -> Result<Reply, Reply> {
        let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&arrived.body) else {
            return Err(refused(400, "malformed_request"));
        };
        if arrived.key.is_some() || body.keys().any(|key| key != "from") {
            return Err(refused(400, "malformed_request"));
        }
        if self.has(Fault::RewritesTheLog) {
            self.rewrite();
        }
        let Some(from) = body.get("from") else {
            return Ok((200, self.head()));
        };
        let count = from["count"].as_u64().unwrap_or_default() as usize;
        let begins = match count.checked_sub(1) {
            None => from["hash"] == zeros().as_str(),
            Some(last) => self
                .log
                .get(last)
                .is_some_and(|e| e["hash"] == from["hash"]),
        };
        if begins && self.has(Fault::VerifiesToAShorterHead) {
            return Ok((200, json!({"count": 0, "hash": zeros()})));
        }
        if begins || self.has(Fault::VerifiesAnything) {
            return Ok((200, self.head()));
        }
        if self.has(Fault::CallsAMismatchAConflict) {
            return Err(refused(409, "conflict"));
        }
        Err(refused(409, "log_mismatch"))
    }
}
