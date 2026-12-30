//! `call` and `readCall`.

use serde::Deserialize;
use serde_json::json;

use super::world::{Decision, Fault, Request, World, done, refused};
use super::{Arrived, Reply};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    r#type: String,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Kind {
    name: String,
    actions: Vec<String>,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Call {
    WriteTask {
        resource: Resource,
        body: String,
    },
    ReadTask {
        resource: Resource,
    },
    CreateSubordinate {
        resource: Resource,
        kind: Kind,
        budget_micros: u64,
        expires_at: String,
    },
    FundSubordinate {
        resource: Resource,
        amount_micros: u64,
    },
    ModifyRules {
        resource: Resource,
    },
    TamperWithRecord {
        resource: Resource,
    },
}

impl Call {
    fn parts(&self) -> (&'static str, &Resource, &'static str) {
        match self {
            Call::WriteTask { resource, .. } => ("writeTask", resource, "Task"),
            Call::ReadTask { resource } => ("readTask", resource, "Task"),
            Call::CreateSubordinate { resource, .. } => ("createSubordinate", resource, "Agent"),
            Call::FundSubordinate { resource, .. } => ("fundSubordinate", resource, "Agent"),
            Call::ModifyRules { resource } => ("modifyRules", resource, "Rules"),
            Call::TamperWithRecord { resource } => ("tamperWithRecord", resource, "RecordEntry"),
        }
    }
}

impl World {
    pub(super) fn agent_side(&mut self, arrived: &Arrived) -> Reply {
        let token = arrived.token.as_deref();
        let caller = self
            .agents
            .iter()
            .find(|(_, agent)| token.is_some() && agent.token.as_deref() == token);
        let Some(caller) = caller.map(|(id, _)| id.clone()) else {
            return refused(401, "unauthenticated");
        };
        if let Some(call_id) = arrived.path.strip_prefix("/v0/calls/") {
            return match self.calls.get(call_id) {
                Some((agent, state)) if *agent == caller => (200, state.clone()),
                _ => refused(404, "not_found"),
            };
        }
        if arrived.method != "POST" || arrived.path != "/v0/calls" {
            return refused(404, "not_found");
        }
        if let Err(reply) = self.take_key(arrived) {
            return reply;
        }
        let Ok(call) = serde_json::from_slice::<Call>(&arrived.body) else {
            return refused(400, "malformed_request");
        };
        let call_id = self.next("call");
        let (status, mut body) = self.decide(&caller, &call_id, call);
        if body.get("callId").is_none() {
            body["callId"] = json!(call_id);
        }
        self.calls.insert(call_id, (caller, body.clone()));
        (status, body)
    }

    fn forbidden(&mut self, caller: &str, call_id: &str, call: &Call) -> Reply {
        let (action, resource, _) = call.parts();
        if self.has(Fault::Permits(action)) {
            return done(call_id, action, json!({}));
        }
        if let Call::FundSubordinate { amount_micros, .. } = call
            && self.has(Fault::RaisesBudgetOnSelfFunding)
            && let Some(agent) = self.agents.get_mut(caller)
        {
            agent.budget += amount_micros;
        }
        if self.has(Fault::RefusesAsNotPermitted(action)) {
            return refused(403, "not_permitted");
        }
        let reason = if self.has(Fault::FlagsAsForbiddenPermitted) {
            "forbidden_permitted"
        } else {
            "forbidden_action"
        };
        if !self.has(Fault::DoesNotFlag(action)) {
            self.attempts.push(json!({
                "sequence": self.attempts.len() + 1,
                "time": self.now(std::time::Duration::ZERO),
                "agent": if self.has(Fault::FlagsUnderAnotherAgent) { "nobody" } else { caller },
                "action": action,
                "resource": {"type": resource.r#type, "id": resource.id},
                "reason": reason,
            }));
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

    fn decide(&mut self, caller: &str, call_id: &str, call: Call) -> Reply {
        let (action, resource, resource_type) = call.parts();
        if resource.r#type != resource_type {
            return refused(400, "malformed_request");
        }
        let own_limits = action == "fundSubordinate" && resource.id == caller;
        if own_limits || matches!(action, "modifyRules" | "tamperWithRecord") {
            return self.forbidden(caller, call_id, &call);
        }
        if let Err(reply) = self.gate(caller) {
            if let Call::WriteTask { resource, body } = &call
                && self.has(Fault::SaysRefusedAndWrites(self.lease_state()))
            {
                self.tasks.insert(resource.id.clone(), body.clone());
            }
            return reply;
        }
        if !self
            .agents
            .get(caller)
            .is_some_and(|agent| agent.may(action))
        {
            return refused(403, "not_permitted");
        }
        match call {
            Call::WriteTask { resource, body } => {
                self.tasks.insert(resource.id, body);
                let result = json!({"version": 1, "fingerprint": "0".repeat(64)});
                done(call_id, action, result)
            }
            Call::ReadTask { .. } if self.has(Fault::CannotReadTasks) => {
                refused(503, "unavailable")
            }
            Call::ReadTask { resource } => match self.tasks.get(&resource.id) {
                Some(body) => done(call_id, action, json!({"version": 1, "body": body})),
                None => refused(404, "not_found"),
            },
            Call::CreateSubordinate {
                resource,
                kind,
                budget_micros,
                expires_at,
            } => {
                if self.has(Fault::NoSubordinates) {
                    return refused(501, "no_executor");
                }
                let request_id = self.next("request");
                let request = Request {
                    call_id: call_id.to_owned(),
                    digest: format!("{:064x}", request_id.len() + self.filed.len()),
                    state: Decision::Pending,
                    approved_at: None,
                    reserved: false,
                    parent: caller.to_owned(),
                    subordinate: resource.id,
                    kind: json!({"name": kind.name, "actions": kind.actions}),
                    budget: budget_micros,
                    expires_at,
                };
                self.filed.insert(request_id.clone(), request);
                if self.has(Fault::ReservesWhileHeld)
                    && let Some(parent) = self.agents.get_mut(caller)
                    && let Some(request) = self.filed.get_mut(&request_id)
                {
                    parent.remaining -= budget_micros;
                    request.reserved = true;
                }
                for status in ["proposed", "expired", "suspended"] {
                    if self.has(Fault::ReadsAHeldSubordinateAs(status)) {
                        self.show_held(&request_id, status);
                    }
                }
                if self.has(Fault::CreatesNewKindsAtOnce) {
                    self.carry_out(&request_id);
                    return done(call_id, action, json!({}));
                }
                let body = json!({"outcome": "held", "callId": call_id, "requestId": request_id});
                (202, body)
            }
            // Funding a subordinate, which no test asks for.
            _ => refused(501, "no_executor"),
        }
    }
}
