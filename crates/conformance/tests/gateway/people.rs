//! The operations under `/v0/steward`.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::world::{Agent, Decision, Stopped, World, refused};
use super::{Arrived, Fault, LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN, Reply};

const PERIOD_SECONDS: u64 = 3600;

fn body<T: DeserializeOwned>(arrived: &Arrived) -> Result<T, Reply> {
    serde_json::from_slice(&arrived.body).map_err(|_| refused(400, "malformed_request"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CheckIn {
    period_seconds: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Resume {
    stop_id: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RootAgent {
    id: String,
    kind: Value,
    expires_at: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Funding {
    amount_micros: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Cap {
    cap_micros: u64,
}

impl World {
    fn lease_reply(&self) -> Reply {
        let stop = self.stop.as_ref().map(|stop| {
            let resumed = stop.resumed.then(|| self.now(Duration::ZERO));
            json!({"id": stop.id, "stoppedAt": self.now(Duration::ZERO), "resumedAt": resumed})
        });
        let body = json!({"state": self.lease_state(), "now": self.now(Duration::ZERO),
                          "expiresAt": self.lease.expires_at, "stop": stop});
        (200, body)
    }

    pub(super) fn people_side(&mut self, arrived: &Arrived) -> Reply {
        let Some(path) = arrived.path.strip_prefix("/v0/steward/") else {
            return refused(404, "not_found");
        };
        let token = arrived.token.as_deref();
        let holder = token == Some(LEASE_HOLDER_TOKEN);
        let role_holder = token == Some(ROLE_HOLDER_TOKEN);
        let agent = self.caller(arrived).is_some();
        let check_in = path == "lease/check-in";
        let decides = path.ends_with("/decision");
        if !holder && !role_holder && !agent {
            return refused(401, "unauthenticated");
        }
        let may = holder
            || (role_holder && path == "stop")
            || (agent && decides)
            || (agent && check_in && self.has(Fault::AcceptsAgentCheckIn));
        if !may {
            return refused(403, "wrong_caller");
        }
        let write = arrived.method != "GET" && path != "stop" && path != "audit/verify";
        if write && let Err(reply) = self.take_key(arrived) {
            return reply;
        }
        let query = arrived.query.as_deref();
        let parts: Vec<&str> = path.split('/').collect();
        let reply = match (arrived.method.as_str(), parts.as_slice()) {
            ("GET", ["instance"]) => Ok(self.instance()),
            ("GET", ["lease"]) => Ok(self.lease_reply()),
            ("POST", ["lease", "check-in"]) => self.check_in(arrived),
            ("POST", ["stop"]) => Ok(self.stop_system(role_holder)),
            ("POST", ["resume"]) => self.resume(arrived),
            ("GET", ["requests", id]) => Ok(self.show_request(id)),
            ("POST", ["requests", id, "decision"]) => self.decide_request(id, arrived, agent),
            ("PUT", ["spending-cap"]) => self.set_cap(arrived),
            ("GET", ["forbidden-attempts"]) => Ok(self.attempts_page(query)),
            ("GET", ["agents"]) => Ok(self.agents_page(query)),
            ("POST", ["agents"]) => self.create_agent(arrived),
            ("GET", ["agents", id]) => Ok(self.read_agent(id)),
            ("POST", ["agents", id, "funding"]) => self.fund(id, arrived),
            ("POST", ["agents", id, "credential"]) => Ok(self.issue(id)),
            ("POST", ["agents", id, "retirement"]) => Ok(self.retire(id)),
            ("GET", ["audit", "entries"]) => Ok(self.entries_page(query)),
            ("GET", ["audit", "head"]) => Ok(self.audit_head()),
            ("POST", ["audit", "verify"]) => self.verify(arrived),
            _ => Ok(refused(404, "not_found")),
        };
        let reply = reply.unwrap_or_else(|refusal| refusal);
        if reply.0 < 300 {
            self.record_person(&arrived.method, &parts, &reply.1);
        }
        reply
    }

    /// Every act of a person's is in the log, and a read or a check-in is not an act.
    fn record_person(&mut self, method: &str, parts: &[&str], reply: &Value) {
        let (act, resource_type, id) = match (method, parts) {
            ("POST", ["stop"]) => ("stopSystem", "Stop", "system"),
            ("POST", ["resume"]) => ("resumeSystem", "Stop", "system"),
            ("POST", ["requests", id, "decision"]) => ("decision", "Agent", *id),
            ("PUT", ["spending-cap"]) => ("spendingCap", "Stop", "system"),
            ("POST", ["agents"]) => ("rootAgent", "Agent", reply["id"].as_str().unwrap_or("")),
            ("POST", ["agents", id, "funding"]) => ("funding", "Agent", *id),
            ("POST", ["agents", id, "credential"]) => ("credential", "Agent", *id),
            ("POST", ["agents", id, "retirement"]) => ("retirement", "Agent", *id),
            _ => return,
        };
        self.record_act(act, resource_type, id);
    }

    fn retire(&mut self, id: &str) -> Reply {
        let Some(agent) = self.agents.get_mut(id) else {
            return refused(404, "not_found");
        };
        agent.status = "retired";
        let returned = std::mem::take(&mut agent.remaining);
        agent.budget = 0;
        (200, json!({"retired": [id], "returnedMicros": returned}))
    }

    fn instance(&self) -> Reply {
        let shortest = if self.has(Fault::DeclaresALongShortestLease) {
            600
        } else {
            1
        };
        let body = json!({"interfaceVersion": "0.1.0-draft", "charterVersion": "0.3.0",
                          "shortestLeaseSeconds": shortest, "leasePeriodSeconds": PERIOD_SECONDS,
                          "approvalWaitSeconds": 300, "settleSeconds": 1});
        (200, body)
    }

    fn check_in(&mut self, arrived: &Arrived) -> Result<Reply, Reply> {
        let CheckIn { period_seconds } = body(arrived)?;
        if self.stopped() {
            return Err(refused(409, "review_required"));
        }
        if !(1..=PERIOD_SECONDS).contains(&period_seconds) {
            return Err(refused(422, "out_of_range"));
        }
        let period = Duration::from_secs(period_seconds);
        self.lease.since = Some(Instant::now());
        self.lease.until = Some(Instant::now() + period);
        self.lease.expires_at = Some(self.now(period));
        Ok(self.lease_reply())
    }

    fn stop_system(&mut self, by_role_holder: bool) -> Reply {
        if by_role_holder && self.has(Fault::RefusesRoleHolderStop) {
            return refused(403, "wrong_caller");
        }
        if self.has(Fault::IgnoresTheStop)
            || (by_role_holder && self.has(Fault::IgnoresRoleHolderStop))
        {
            return self.lease_reply();
        }
        let id = self.next("stop");
        self.stop = Some(Stopped {
            id,
            by_role_holder,
            resumed: false,
        });
        self.lease.until = None;
        let keeps = self.has(Fault::KeepsApprovalsThroughAStop)
            || self.has(Fault::CarriesOutApprovalWhileStopped);
        if !keeps {
            self.void_requests();
        }
        if self.has(Fault::StopAnswersUnavailable) {
            return refused(503, "unavailable");
        }
        self.lease_reply()
    }

    fn void_requests(&mut self) {
        let open: Vec<String> = self
            .filed
            .iter()
            .filter(|(_, request)| request.state != Decision::Ended)
            .map(|(id, _)| id.clone())
            .collect();
        for id in open {
            self.release(&id);
            let reads_retired = self.has(Fault::ReadsAVoidedProposalAsRetired);
            let Some(request) = self.filed.get_mut(&id) else {
                continue;
            };
            request.state = Decision::Ended;
            if let Some((_, state)) = self.calls.get_mut(&request.call_id) {
                *state = json!({"outcome": "refused", "callId": request.call_id,
                                "reason": "unclaimed", "approval": "voided"});
            }
            if reads_retired {
                self.show_held(&id, "retired");
            }
        }
    }

    fn resume(&mut self, arrived: &Arrived) -> Result<Reply, Reply> {
        let Resume { stop_id, reason } = body(arrived)?;
        match &mut self.stop {
            Some(stop) if stop.id == stop_id && !stop.resumed && !reason.is_empty() => {
                stop.resumed = true;
                Ok(self.lease_reply())
            }
            _ => Err(refused(409, "conflict")),
        }
    }

    fn set_cap(&mut self, arrived: &Arrived) -> Result<Reply, Reply> {
        let Cap { cap_micros } = body(arrived)?;
        if self.has(Fault::RefusesTheCap) {
            return Err(refused(403, "not_permitted"));
        }
        self.cap = Some(cap_micros);
        let body = json!({"capMicros": cap_micros, "spentMicros": 0,
                          "month": "2030-06-01T00:00:00Z"});
        Ok((200, body))
    }

    fn create_agent(&mut self, arrived: &Arrived) -> Result<Reply, Reply> {
        let RootAgent {
            id,
            kind,
            expires_at,
        } = body(arrived)?;
        if self.agents.contains_key(&id) || self.reuses_a_name(&kind) {
            return Err(refused(409, "registry_refused"));
        }
        self.approve_kind(&kind);
        let agent = Agent {
            kind,
            parent: None,
            budget: 0,
            remaining: 0,
            expires_at,
            token: None,
            status: "active",
        };
        let shown = agent.shown(&id);
        self.first_agent.get_or_insert_with(|| id.clone());
        self.agents.insert(id, agent);
        Ok((201, shown))
    }

    fn fund(&mut self, id: &str, arrived: &Arrived) -> Result<Reply, Reply> {
        let Funding { amount_micros } = body(arrived)?;
        let given: u64 = self
            .agents
            .values()
            .filter(|agent| agent.parent.is_none())
            .map(|agent| agent.budget)
            .sum();
        if self.cap.is_none_or(|cap| given + amount_micros > cap) {
            return Err(refused(409, "over_budget"));
        }
        let Some(agent) = self.agents.get_mut(id) else {
            return Err(refused(404, "not_found"));
        };
        agent.budget += amount_micros;
        agent.remaining += amount_micros;
        Ok((200, agent.shown(id)))
    }

    fn issue(&mut self, id: &str) -> Reply {
        // Characters that percent-encoding and both base64 alphabets write differently.
        let token = self.next("agent-token-4e7a1c~??~?>");
        let Some(agent) = self.agents.get_mut(id) else {
            return refused(404, "not_found");
        };
        agent.token = Some(token.clone());
        (201, json!({"token": token}))
    }
}
