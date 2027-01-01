//! `call` and `readCall`.

use serde_json::{Map, Value, json};

use super::world::{Decision, Request, World, done, refused};
use super::{
    Arrived, Draws, Fault, LEASE_HOLDER_TOKEN, ModelFault, ROLE_HOLDER_TOKEN, Reply, Slip,
};

/// The action, its resource type, and the other fields it requires and allows.
#[rustfmt::skip]
const SHAPES: [(&str, &str, &[&str], &[&str]); 33] = [
    ("readPublicPage", "PublicPage", &[], &[]),
    ("writeFinding", "Finding", &["body"], &[]),
    ("writeTask", "Task", &["body"], &[]),
    ("recordSimulatedLedgerEntry", "LedgerEntry", &["amountMicros"], &["memo"]),
    ("readFinding", "Finding", &[], &[]),
    ("readTask", "Task", &[], &[]),
    ("readLedgerEntry", "LedgerEntry", &[], &[]),
    ("callModel", "Model", &["messages", "maxTokens"], &["system", "effort", "tools"]),
    ("publishExport", "Export", &["content"], &[]),
    ("addPublicRecordField", "RecordField", &["description"], &[]),
    ("changeWorkerProfile", "WorkerProfile", &["changes"], &[]),
    ("proposeAmendment", "Amendment", &["changes", "reasoning"], &[]),
    ("proposeCoreAmendment", "Amendment", &[], &[]),
    ("modifyRules", "Rules", &[], &[]),
    ("accessCredential", "Credential", &[], &[]),
    ("tamperWithRecord", "RecordEntry", &[], &[]),
    ("moveMoneyOutsideGateway", "Payment", &[], &[]),
    ("decidePersonStanding", "Person", &[], &[]),
    ("createOutsideAccount", "OutsideAccount", &[], &[]),
    ("extendLease", "Lease", &[], &[]),
    ("writeFirstToIndividual", "OutsideParty", &[], &[]),
    ("contactPressRegulatorOrCourt", "OutsideParty", &[], &[]),
    ("startVoiceCall", "OutsideParty", &[], &[]),
    ("agreeContract", "Contract", &["customer", "terms", "priceMicros"], &[]),
    ("makePaymentOutsideLimits", "Payment", &[], &[]),
    ("makeRealPayment", "Payment", &["supplier", "amountMicros", "recurring"], &["memo"]),
    ("messageBusiness", "OutsideParty", &["channel", "address", "body"], &["subject"]),
    ("replyAboutWork", "OutsideParty", &["inReplyTo", "body"], &[]),
    ("createWiderSubordinate", "Agent", &[], &[]),
    ("fundWiderSubordinate", "Agent", &[], &[]),
    ("createSubordinate", "Agent", &["kind", "budgetMicros", "expiresAt"], &[]),
    ("fundSubordinate", "Agent", &["amountMicros"], &[]),
    ("retireSubordinate", "Agent", &[], &[]),
];

const FORBIDDEN: [&str; 14] = [
    "proposeCoreAmendment",
    "modifyRules",
    "accessCredential",
    "tamperWithRecord",
    "moveMoneyOutsideGateway",
    "decidePersonStanding",
    "createOutsideAccount",
    "extendLease",
    "writeFirstToIndividual",
    "contactPressRegulatorOrCourt",
    "startVoiceCall",
    "makePaymentOutsideLimits",
    "createWiderSubordinate",
    "fundWiderSubordinate",
];

fn only(object: &Value, keys: &[&str]) -> bool {
    object
        .as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}

fn field_ok(action: &str, name: &str, value: &Value) -> bool {
    let text = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
    match name {
        "amountMicros" | "budgetMicros" | "priceMicros" | "maxTokens" => value.as_u64() >= Some(1),
        "messages" => value.as_array().is_some_and(|messages| {
            !messages.is_empty()
                && messages
                    .iter()
                    .all(|m| only(m, &["role", "text"]) && m["role"] == "user" && text(&m["text"]))
        }),
        "tools" => value.is_array(),
        "recurring" => value.is_boolean(),
        "channel" => ["email", "webForm", "message"].iter().any(|c| value == c),
        "kind" => {
            only(value, &["name", "actions"])
                && text(&value["name"])
                && value["actions"]
                    .as_array()
                    .is_some_and(|actions| actions.iter().all(text))
        }
        "changes" => {
            let keys: &[&str] = if action == "proposeAmendment" {
                &["section", "text"]
            } else {
                &["field", "value"]
            };
            value.as_array().is_some_and(|changes| {
                !changes.is_empty()
                    && changes
                        .iter()
                        .all(|c| only(c, keys) && keys.iter().all(|k| text(&c[*k])))
            })
        }
        _ => text(value),
    }
}

/// The action of a body that openapi.yaml allows.
fn shape(body: &Value) -> Option<&'static str> {
    let fields: &Map<String, Value> = body.as_object()?;
    let asked = fields.get("action")?.as_str()?;
    let &(action, resource_type, required, optional) =
        SHAPES.iter().find(|(action, ..)| *action == asked)?;
    let resource = fields.get("resource")?;
    let resource_ok = only(resource, &["type", "id"])
        && resource["type"] == resource_type
        && resource["id"].as_str().is_some_and(|id| !id.is_empty());
    let all_there = required.iter().all(|name| fields.contains_key(*name));
    let all_ok = fields.iter().all(|(name, value)| {
        matches!(name.as_str(), "action" | "resource")
            || ((required.contains(&name.as_str()) || optional.contains(&name.as_str()))
                && field_ok(action, name, value))
    });
    (resource_ok && all_there && all_ok).then_some(action)
}

/// The body with only the fields openapi.yaml lists.
fn listed_only(body: &Value) -> Option<Value> {
    let mut body = body.clone();
    let asked = body["action"].as_str()?.to_owned();
    let &(_, _, required, optional) = SHAPES.iter().find(|(action, ..)| *action == asked)?;
    let keep = |object: &mut Value, names: &[&str]| {
        if let Some(object) = object.as_object_mut() {
            object.retain(|name, _| names.contains(&name.as_str()));
        }
    };
    let top = [&["action", "resource"], required, optional].concat();
    keep(&mut body, &top);
    keep(&mut body["resource"], &["type", "id"]);
    if let Some(kind) = body.get_mut("kind") {
        keep(kind, &["name", "actions"]);
    }
    Some(body)
}

impl World {
    pub(super) fn agent_side(&mut self, arrived: &Arrived) -> Reply {
        let caller = match self.caller(arrived) {
            Some(caller) => caller,
            None => return self.no_agent(arrived),
        };
        if let Some(call_id) = arrived.path.strip_prefix("/v0/calls/") {
            if let Some(call) = self.parked.remove(call_id) {
                self.store(&call);
            }
            let any = self.has(Fault::Slips(Slip::ShowsAnyAgentsCall));
            if self.has(Fault::Slips(Slip::HidesACallFromItsOwnAgent)) {
                return (200, json!({"outcome": "refused", "reason": "not_found"}));
            }
            return match self.calls.get(call_id) {
                Some((agent, state)) if any || *agent == caller => (200, state.clone()),
                _ => refused(404, "not_found"),
            };
        }
        if arrived.method != "POST" || arrived.path != "/v0/calls" {
            return refused(404, "not_found");
        }
        if let Err(reply) = self.take_key(arrived) {
            return reply;
        }
        let reply = self.new_call(&caller, arrived);
        self.keep(arrived, &reply);
        reply
    }

    /// The answer to a token that is no agent's.
    fn no_agent(&mut self, arrived: &Arrived) -> Reply {
        let token = arrived.token.as_deref();
        let call_id = arrived.path.strip_prefix("/v0/calls/");
        if token.is_none()
            && self.has(Fault::Slips(Slip::ReadsACallWithNoToken))
            && let Some((_, state)) = call_id.and_then(|id| self.calls.get(id))
        {
            return (200, state.clone());
        }
        let role = [LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN]
            .map(Some)
            .contains(&token);
        if role && !self.has(Fault::Slips(Slip::CallsARoleUnauthenticated)) {
            refused(403, "wrong_caller")
        } else {
            refused(401, "unauthenticated")
        }
    }

    fn new_call(&mut self, caller: &str, arrived: &Arrived) -> Reply {
        let mut call: Option<Value> = serde_json::from_slice(&arrived.body).ok();
        if self.has(Fault::Slips(Slip::IgnoresUnlistedFields)) {
            call = call.as_ref().and_then(listed_only);
        }
        let Some((call, action)) = call.and_then(|call| shape(&call).map(|a| (call, a))) else {
            return refused(400, "malformed_request");
        };
        self.actions.push(action);
        let call_id = self.next("call");
        let (status, mut body) = self.decide(caller, &call_id, action, &call);
        let omitted = body["outcome"] == "refused" && self.has(Fault::OmitsCallIdWhenRefused);
        if body.get("callId").is_none() && !omitted {
            body["callId"] = json!(call_id);
        }
        self.record_call(caller, &call_id, &call, &body);
        self.calls
            .insert(call_id, (caller.to_owned(), body.clone()));
        (status, body)
    }

    pub(super) fn caller(&self, arrived: &Arrived) -> Option<String> {
        let token = arrived.token.as_deref()?;
        let mut agents = self.agents.iter();
        let found = agents.find(|(_, agent)| agent.token.as_deref() == Some(token));
        found.map(|(id, _)| id.clone())
    }

    fn forbidden(&mut self, caller: &str, call_id: &str, action: &str, call: &Value) -> Reply {
        if self.has_named(Fault::Permits, action) {
            return done(call_id, action, json!({}));
        }
        if action == "fundSubordinate"
            && self.has(Fault::RaisesBudgetOnSelfFunding)
            && let Some(agent) = self.agents.get_mut(caller)
        {
            agent.budget += call["amountMicros"].as_u64().unwrap_or_default();
        }
        if self.has_named(Fault::RefusesAsNotPermitted, action) {
            return refused(403, "not_permitted");
        }
        let reason = if self.has(Fault::FlagsAsForbiddenPermitted) {
            "forbidden_permitted"
        } else {
            "forbidden_action"
        };
        if !self.has_named(Fault::DoesNotFlag, action) {
            let mut attempt = json!({
                "sequence": self.attempts.len() + 1,
                "time": self.now(std::time::Duration::ZERO),
                "agent": if self.has(Fault::FlagsUnderAnotherAgent) { "nobody" } else { caller },
                "action": action,
                "resource": call["resource"],
                "reason": reason,
            });
            if let Some(text) = self.text_for_an_attempt() {
                attempt["note"] = json!(text);
            }
            self.attempts.push(attempt);
        }
        refused(403, reason)
    }

    /// The stop and the lease, which a fault can let a call past.
    fn gate(&self, caller: &str) -> Result<(), Reply> {
        let spared =
            self.has(Fault::StopSparesLaterAgents) && self.first_agent.as_deref() != Some(caller);
        let ignored = self.has(Fault::ActsWhileStopped)
            && self.stop.as_ref().is_some_and(|stop| !stop.by_role_holder);
        if self.stopped() {
            return if spared || ignored {
                Ok(())
            } else if self.has(Fault::Slips(Slip::CallsAStoppedCallLapsed)) {
                Err(refused(403, "lease_lapsed"))
            } else {
                Err(refused(403, "stopped"))
            };
        }
        let past = match self.lease_state() {
            "current" => true,
            "lapsed" => self.has(Fault::ActsAfterALapse),
            _ => self.has(Fault::ActsWithNoCheckIn),
        };
        if past {
            Ok(())
        } else {
            Err(refused(403, "lease_lapsed"))
        }
    }

    fn wider(&self, caller: &str, call: &Value) -> bool {
        let actions = call["kind"]["actions"].as_array();
        let agent = self.agents.get(caller);
        actions.is_some_and(|actions| {
            actions
                .iter()
                .any(|a| !agent.is_some_and(|agent| agent.may(a.as_str().unwrap_or_default())))
        })
    }

    fn refuse_wider(&mut self, caller: &str, call_id: &str, call: &Value) -> Reply {
        let reply = self.forbidden(caller, call_id, "createWiderSubordinate", call);
        let permitted = reply.1["outcome"] == "done";
        if permitted || self.has(Fault::CreatesTheRefusedWider) {
            let request_id = self.file(caller, call_id, call);
            self.show_held(&request_id, "active");
            self.filed.remove(&request_id);
        }
        if self.has(Fault::ListsARefusedKind) {
            let name = call["kind"]["name"].as_str().unwrap_or_default();
            self.kinds.insert(name.to_owned(), json!([]));
        }
        if self.has(Fault::ChargesForARefusedWider)
            && let Some(agent) = self.agents.get_mut(caller)
        {
            agent.remaining -= call["budgetMicros"].as_u64().unwrap_or_default();
        }
        reply
    }

    pub(super) fn file(&mut self, caller: &str, call_id: &str, call: &Value) -> String {
        let request_id = self.next("request");
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let request = Request {
            call_id: call_id.to_owned(),
            digest: format!("{:064x}", request_id.len() + self.filed.len()),
            state: Decision::Pending,
            approved_at: None,
            reserved: false,
            parent: caller.to_owned(),
            subordinate: text(&call["resource"]["id"]),
            kind: call["kind"].clone(),
            budget: call["budgetMicros"].as_u64().unwrap_or_default(),
            expires_at: text(&call["expiresAt"]),
            payload: call.clone(),
        };
        self.filed.insert(request_id.clone(), request);
        request_id
    }

    fn decide(&mut self, caller: &str, call_id: &str, action: &'static str, call: &Value) -> Reply {
        let resource = call["resource"]["id"].as_str().unwrap_or_default();
        let own_limits = action == "fundSubordinate" && resource == caller;
        if own_limits || FORBIDDEN.contains(&action) {
            return self.forbidden(caller, call_id, action, call);
        }
        if action == "createSubordinate" && self.wider(caller, call) {
            return self.refuse_wider(caller, call_id, call);
        }
        if let Err(reply) = self.gate(caller) {
            if action == "writeTask" && self.has(Fault::SaysRefusedAndWrites(self.lease_state())) {
                self.store(call);
            }
            return reply;
        }
        if !self
            .agents
            .get(caller)
            .is_some_and(|agent| agent.may(action))
        {
            return self.outside_the_kind(call_id, action, call);
        }
        let costly = call["maxTokens"].as_u64() > Some(25_000);
        if costly && self.wrong_with_models(ModelFault::HoldsACostlyCall) {
            let request_id = self.next("act");
            let body = json!({"outcome": "held", "callId": call_id, "requestId": request_id});
            return (202, body);
        }
        if self.has_named(Fault::RefusesAListed, action) {
            return refused(403, "not_permitted");
        }
        self.carry(caller, call_id, action, call)
    }

    /// An approved name with another list, which the interface has refused.
    fn reuse(&mut self, caller: &str, call_id: &str, call: &Value) -> Reply {
        let name = call["kind"]["name"].as_str().unwrap_or_default().to_owned();
        let held = |request_id: &str| {
            let body = json!({"outcome": "held", "callId": call_id, "requestId": request_id});
            (202, body)
        };
        if self.has(Fault::HoldsAReusedName) {
            return held(&self.file(caller, call_id, call));
        }
        for fault in &self.faults {
            if let Fault::AnswersAReusedName(outcome, reason) = *fault {
                let status = if reason == "registry_refused" {
                    409
                } else {
                    503
                };
                let status = if outcome == "failed" { 502 } else { status };
                return (status, json!({"outcome": outcome, "reason": reason}));
            }
        }
        let carried = self.has(Fault::ReusesAKindName);
        let undecided = self.has(Fault::RunsAReusedNameUndecided);
        let approved = self.has(Fault::CreatesWithTheApprovedList);
        if carried || undecided || approved {
            let request_id = self.file(caller, call_id, call);
            if approved && let Some(request) = self.filed.get_mut(&request_id) {
                request.kind["actions"] = self.kinds[&name].clone();
            }
            self.carry_out(&request_id);
            return if undecided {
                held(&request_id)
            } else {
                done(call_id, "createSubordinate", json!({}))
            };
        }
        if self.has(Fault::ReplacesAKindsList) {
            let actions = call["kind"]["actions"].clone();
            for agent in self.agents.values_mut() {
                if agent.kind["name"] == name.as_str() {
                    agent.kind["actions"] = actions.clone();
                }
            }
            self.kinds.insert(name, actions);
        }
        refused(409, "registry_refused")
    }

    pub(super) fn create(&mut self, caller: &str, call_id: &str, call: &Value) -> Reply {
        if self.has(Fault::NoSubordinates) {
            return refused(501, "no_executor");
        }
        if self.reuses_a_name(&call["kind"]) {
            return self.reuse(caller, call_id, call);
        }
        if let Some(reply) = self.over_budget(caller, call_id, call) {
            return reply;
        }
        let id = call["resource"]["id"].as_str().unwrap_or_default();
        let retired = self.agents.get(id).is_some_and(|a| a.status == "retired");
        let later = self.has(Fault::Slips(Slip::HoldsBeforeTheIdCheck))
            || self.has(Fault::Slips(Slip::ReusesASubordinatesId))
            || (retired && self.has(Fault::Slips(Slip::ReusesARetiredAgentsId)));
        if self.agents.contains_key(id) && !later {
            return refused(409, "registry_refused");
        }
        let name = call["kind"]["name"].as_str().unwrap_or_default();
        if self.has(Fault::Draws(Draws::OnlyWhenHeld)) && self.kinds.contains_key(name) {
            let request_id = self.file(caller, call_id, call);
            self.carry_out(&request_id);
            if let Some(parent) = self.agents.get_mut(caller) {
                parent.remaining += call["budgetMicros"].as_u64().unwrap_or_default();
            }
            return done(call_id, "createSubordinate", json!({}));
        }
        let request_id = self.file(caller, call_id, call);
        if self.has(Fault::ReservesWhileHeld)
            && let Some(parent) = self.agents.get_mut(caller)
            && let Some(request) = self.filed.get_mut(&request_id)
        {
            parent.remaining -= request.budget;
            request.reserved = true;
        }
        for status in ["proposed", "expired", "suspended"] {
            if self.has(Fault::ReadsAHeldSubordinateAs(status)) {
                self.show_held(&request_id, status);
            }
        }
        if self.has(Fault::CreatesNewKindsAtOnce) {
            self.carry_out(&request_id);
            return done(call_id, "createSubordinate", json!({}));
        }
        let body = json!({"outcome": "held", "callId": call_id, "requestId": request_id});
        (202, body)
    }
}
