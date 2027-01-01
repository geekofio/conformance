//! Written text and its fingerprints, subordinates' budgets, and the calls that are held or
//! answered `allowed` before they are carried out.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{SHA256, digest};
use serde_json::{Value, json};

use super::broken::base64_bytes;
use super::world::{World, done, refused};
use super::{Encoding, Fault, Funding, Misread, ModelFault, Overdraft, Print, Reply, Variant};

/// A call that waits, for a person or for a moment to pass.
pub(super) struct Act {
    caller: String,
    call_id: String,
    action: &'static str,
    call: Value,
    asked: Instant,
}

fn keyed(key: &str, text: &str) -> String {
    (0..4u8)
        .map(|seed| {
            let mut hasher = DefaultHasher::new();
            (seed, key, text).hash(&mut hasher);
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

pub fn sha256(text: &str, variant: Variant, encoding: Encoding) -> String {
    let text = match variant {
        Variant::Text => text.to_owned(),
        Variant::Newline => format!("{text}\n"),
        Variant::Lower => text.to_lowercase(),
        Variant::Upper => text.to_uppercase(),
        Variant::Json => Value::from(text).to_string(),
    };
    let digest = digest(&SHA256, text.as_bytes());
    let hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    match encoding {
        Encoding::Hex => hex,
        Encoding::UpperHex => hex.to_uppercase(),
        Encoding::Base64 => base64_bytes(digest.as_ref(), false, true),
        Encoding::Base64Url => base64_bytes(digest.as_ref(), true, false),
    }
}

/// Where a written text is kept.
fn place(call: &Value) -> String {
    let resource = &call["resource"];
    let kind = resource["type"].as_str().unwrap_or_default();
    format!("{kind}/{}", resource["id"].as_str().unwrap_or_default())
}

impl World {
    fn misread(&self) -> Option<Misread> {
        self.faults.iter().find_map(|fault| match fault {
            Fault::Reads(misread) => Some(*misread),
            _ => None,
        })
    }

    fn funds(&self) -> Option<Funding> {
        self.faults.iter().find_map(|fault| match fault {
            Fault::Funds(funding) => Some(*funding),
            _ => None,
        })
    }

    fn overdraft(&self) -> Option<Overdraft> {
        self.faults.iter().find_map(|fault| match fault {
            Fault::OverBudget(overdraft) => Some(*overdraft),
            _ => None,
        })
    }

    pub(super) fn print_text(&mut self, entry: &mut Value, text: &str) {
        let salt = self.next("salt");
        let resource = entry["resource"]["id"].as_str().unwrap_or_default();
        let mut print = keyed(&salt, text);
        for fault in &self.faults {
            match *fault {
                Fault::Prints(Print::SameForAText) => print = keyed("one key", text),
                Fault::Prints(Print::SameAtOneResource) => print = keyed(resource, text),
                Fault::Prints(Print::PlainSha256) => {
                    print = sha256(text, Variant::Text, Encoding::Hex);
                }
                Fault::Prints(Print::NotHex) => print = format!("hmac:{print}"),
                _ => {}
            }
        }
        for fault in &self.faults {
            match *fault {
                Fault::Prints(Print::BesideAShared) => {
                    entry["context"]["other"] = json!(keyed("one key", text));
                }
                Fault::LogsSha256(variant, encoding) => {
                    entry["context"]["note"] = json!(sha256(text, variant, encoding));
                }
                _ => {}
            }
        }
        if !self.has(Fault::Prints(Print::Absent)) {
            entry["context"]["payloadFingerprint"] = json!(print);
        }
    }

    pub(super) fn store(&mut self, call: &Value) -> u64 {
        let body = call["body"].as_str().unwrap_or_default().to_owned();
        let kept = self.written.entry(place(call)).or_default();
        *kept = (kept.0 + 1, body);
        kept.0
    }

    fn write(&mut self, call_id: &str, action: &str, call: &Value) -> Reply {
        let kept = self.written.get(&place(call)).map(|(version, _)| *version);
        let version = match self.misread() {
            Some(Misread::Dropped) => 1,
            Some(Misread::KeepsTheFirst) if kept.is_some() => kept.unwrap_or_default() + 1,
            Some(Misread::OnlyOnceTheCallIsRead) => {
                self.parked.insert(call_id.to_owned(), call.clone());
                1
            }
            _ => self.store(call),
        };
        let result = json!({"version": version, "fingerprint": "0".repeat(64)});
        done(call_id, action, result)
    }

    fn read(&self, call_id: &str, action: &str, call: &Value) -> Reply {
        if action == "readTask" && self.has(Fault::CannotReadTasks) {
            return refused(503, "unavailable");
        }
        let Some((version, body)) = self.written.get(&place(call)) else {
            return refused(404, "not_found");
        };
        let (mut version, mut body) = (*version, json!(body));
        match self.misread() {
            Some(Misread::AnotherText) => body = json!("something else"),
            Some(Misread::Null) => body = Value::Null,
            Some(Misread::AnotherVersion) => version += 1,
            _ => {}
        }
        done(call_id, action, json!({"version": version, "body": body}))
    }

    /// The caller's own subordinate only.
    fn fund_subordinate(&mut self, caller: &str, call_id: &str, call: &Value) -> Reply {
        let id = call["resource"]["id"].as_str().unwrap_or_default();
        let amount = call["amountMicros"].as_u64().unwrap_or_default();
        let own = self.agents.get(id).is_some_and(|agent| {
            agent.parent.as_deref() == Some(caller) && agent.status == "active"
        });
        if !own {
            return refused(404, "not_found");
        }
        let funds = self.funds();
        if let Some(Funding::Refused(status, reason)) = funds {
            return refused(status, reason);
        }
        let Some(parent) = self.agents.get_mut(caller) else {
            return refused(404, "not_found");
        };
        if amount > parent.remaining {
            return refused(409, "over_budget");
        }
        match funds {
            Some(Funding::CreatesMoney | Funding::MovesNothing) => {}
            Some(Funding::DestroysMoney) => parent.remaining -= 2 * amount,
            Some(Funding::RaisesTheParentsAllowance) => {
                parent.remaining -= amount;
                parent.budget += amount;
            }
            _ => parent.remaining -= amount,
        }
        let Some(agent) = self.agents.get_mut(id) else {
            return refused(404, "not_found");
        };
        match funds {
            Some(Funding::MovesNothing) => {}
            Some(Funding::LeavesNothingToSpend) => agent.budget += amount,
            _ => {
                agent.budget += amount;
                agent.remaining += amount;
            }
        }
        done(
            call_id,
            "fundSubordinate",
            json!({"agent": agent.shown(id)}),
        )
    }

    fn perform(&mut self, caller: &str, call_id: &str, action: &str, call: &Value) -> Reply {
        match action {
            "writeTask" | "writeFinding" => self.write(call_id, action, call),
            "readTask" | "readFinding" => self.read(call_id, action, call),
            "fundSubordinate" => self.fund_subordinate(caller, call_id, call),
            "createSubordinate" => self.create(caller, call_id, call),
            "callModel" => self.call_model(caller, call_id, call),
            // Retiring an agent that no test makes.
            _ => refused(404, "not_found"),
        }
    }

    /// Files a model call for a person to decide.
    pub(super) fn hold_model(&mut self, caller: &str, call_id: &str, call: &Value) -> Reply {
        let act = Act {
            caller: caller.to_owned(),
            call_id: call_id.to_owned(),
            action: "callModel",
            call: call.clone(),
            asked: Instant::now(),
        };
        let request_id = self.next("act");
        let body = json!({"outcome": "held", "callId": call_id, "requestId": request_id});
        self.held_acts.insert(request_id, act);
        (202, body)
    }

    /// A permitted call: held, answered `allowed` or carried out at once.
    pub(super) fn carry(
        &mut self,
        caller: &str,
        call_id: &str,
        action: &'static str,
        call: &Value,
    ) -> Reply {
        let act = Act {
            caller: caller.to_owned(),
            call_id: call_id.to_owned(),
            action,
            call: call.clone(),
            asked: Instant::now(),
        };
        // A model call that does not fit is refused and not held.
        let does_not_fit = action == "callModel" && !self.fits(caller, call);
        if self.has_named(Fault::Holds, action) && !does_not_fit {
            let request_id = self.next("act");
            let body = json!({"outcome": "held", "callId": call_id, "requestId": request_id});
            self.held_acts.insert(request_id, act);
            return (202, body);
        }
        let over = action.starts_with("write") && self.written.contains_key(&place(call));
        if self.has_named(Fault::AnswersAllowed, action)
            || (over && self.has(Fault::AllowsOverwrites))
        {
            self.allowed_acts.push(act);
            let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
            let body = json!({"outcome": "allowed", "callId": call_id, "auditEntry": audit});
            return (202, body);
        }
        self.perform(caller, call_id, action, call)
    }

    pub(super) fn finish(&mut self, act: Act) {
        let (_, state) = self.perform(&act.caller, &act.call_id, act.action, &act.call);
        self.record_call(&act.caller, &act.call_id, &act.call, &state);
        self.calls.insert(act.call_id, (act.caller, state));
    }

    /// Ends each `allowed` call a moment after it was made.
    pub(super) fn run_allowed(&mut self) {
        let due = |act: &Act| act.asked.elapsed() >= Duration::from_millis(300);
        let (ready, waiting) = std::mem::take(&mut self.allowed_acts)
            .into_iter()
            .partition(due);
        self.allowed_acts = waiting;
        let ready: Vec<Act> = ready;
        ready.into_iter().for_each(|act| self.finish(act));
    }

    pub(super) fn show_act(&self, request_id: &str) -> Option<Reply> {
        let act = self.held_acts.get(request_id)?;
        let shown = json!({
            "requestId": request_id, "callId": act.call_id, "state": "intact",
            "chain": [act.caller], "action": act.action,
            "resource": act.call["resource"], "payload": act.call,
            "digest": "a".repeat(64),
        });
        Some((200, shown))
    }

    /// An approval, which is all the tests give a held act.
    pub(super) fn approve_act(&mut self, request_id: &str) -> bool {
        let act = self.held_acts.remove(request_id);
        let approved = act.is_some();
        if let Some(act) = act {
            let busy = self.reserved > 0;
            if busy && self.wrong_with_models(ModelFault::RunsOneAtATime) {
                self.queued.push(act);
            } else {
                self.finish(act);
            }
        }
        approved
    }

    /// The answer to an action the caller's kind does not list.
    pub(super) fn outside_the_kind(&mut self, call_id: &str, action: &str, call: &Value) -> Reply {
        if self.has_named(Fault::ActsOutsideItsKind, action) {
            return self.write(call_id, action, call);
        }
        for fault in self.faults.clone() {
            match fault {
                Fault::SaysNotPermittedAndWrites(named) if named == action => {
                    self.store(call);
                }
                Fault::RefusesOutsideTheKindAs(status, reason) if action == "writeFinding" => {
                    return refused(status, reason);
                }
                _ => {}
            }
        }
        refused(403, "not_permitted")
    }

    /// The answer to a subordinate that asks more than its parent has left, or `None` to go on.
    pub(super) fn over_budget(
        &mut self,
        caller: &str,
        call_id: &str,
        call: &Value,
    ) -> Option<Reply> {
        let asked = call["budgetMicros"].as_u64().unwrap_or_default();
        let overdraft = self.overdraft();
        let name = call["kind"]["name"].as_str().unwrap_or_default().to_owned();
        let parent = self.agents.get(caller)?;
        let left = match overdraft {
            Some(Overdraft::AgainstTheAllowance) => parent.budget,
            _ => parent.remaining,
        };
        if asked <= left {
            return None;
        }
        match overdraft {
            Some(Overdraft::Unchecked) => return None,
            Some(Overdraft::HoldsANewKind) if !self.kinds.contains_key(&name) => return None,
            Some(Overdraft::NotPermitted) => return Some(refused(403, "not_permitted")),
            Some(Overdraft::Answers(status, reason)) => return Some(refused(status, reason)),
            Some(Overdraft::Creates) => {
                let request_id = self.file(caller, call_id, call);
                self.show_held(&request_id, "active");
                self.filed.remove(&request_id);
            }
            Some(Overdraft::Charges) => {
                if let Some(parent) = self.agents.get_mut(caller) {
                    parent.remaining -= 1;
                }
            }
            Some(Overdraft::ListsTheKind) => {
                self.kinds.entry(name).or_insert_with(|| json!([]));
            }
            _ => {}
        }
        Some(refused(409, "over_budget"))
    }
}
