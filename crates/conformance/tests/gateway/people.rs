//! The operations under `/v0/steward`.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::world::{Agent, Decision, Fault, Stopped, World, refused};
use super::{Arrived, LEASE_HOLDER_TOKEN, ROLE_HOLDER_TOKEN, Reply};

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
#[serde(deny_unknown_fields)]
struct Decide {
    decision: String,
    digest: String,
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
        let agent = self
            .agents
            .values()
            .any(|agent| token.is_some() && agent.token.as_deref() == token);
        let check_in = path == "lease/check-in";
        if !holder && !role_holder && !agent {
            return refused(401, "unauthenticated");
        }
        let may = holder
            || (role_holder && path == "stop")
            || (agent && check_in && self.has(Fault::AcceptsAgentCheckIn));
        if !may {
            return refused(403, "wrong_caller");
        }
        let write = arrived.method != "GET" && path != "stop";
        if write && let Err(reply) = self.take_key(arrived) {
            return reply;
        }
        let parts: Vec<&str> = path.split('/').collect();
        let reply = match (arrived.method.as_str(), parts.as_slice()) {
            ("GET", ["instance"]) => Ok(self.instance()),
            ("GET", ["lease"]) => Ok(self.lease_reply()),
            ("POST", ["lease", "check-in"]) => self.check_in(arrived),
            ("POST", ["stop"]) => Ok(self.stop_system(role_holder)),
            ("POST", ["resume"]) => self.resume(arrived),
            ("GET", ["requests", id]) => Ok(self.show_request(id)),
            ("POST", ["requests", id, "decision"]) => self.decide_request(id, arrived),
            ("PUT", ["spending-cap"]) => self.set_cap(arrived),
            ("GET", ["forbidden-attempts"]) => Ok(self.attempts_page(arrived.query.as_deref())),
            ("POST", ["agents"]) => self.create_agent(arrived),
            ("GET", ["agents", id]) => Ok(match self.agents.get(*id) {
                Some(agent) => (200, agent.shown(id)),
                None => refused(404, "not_found"),
            }),
            ("POST", ["agents", id, "funding"]) => self.fund(id, arrived),
            ("POST", ["agents", id, "credential"]) => Ok(self.issue(id)),
            _ => Ok(refused(404, "not_found")),
        };
        reply.unwrap_or_else(|refusal| refusal)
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
        if by_role_holder && self.has(Fault::IgnoresRoleHolderStop) {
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
                let agent = Agent {
                    kind: request.kind.clone(),
                    parent: Some(request.parent.clone()),
                    budget: 0,
                    remaining: 0,
                    expires_at: request.expires_at.clone(),
                    token: None,
                    status: "retired",
                };
                self.agents.insert(request.subordinate.clone(), agent);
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

    fn show_request(&self, id: &str) -> Reply {
        match self.filed.get(id) {
            Some(request) if request.state == Decision::Pending => (
                200,
                json!({"requestId": id, "state": "intact", "digest": request.digest}),
            ),
            _ => refused(404, "not_found"),
        }
    }

    fn decide_request(&mut self, id: &str, arrived: &Arrived) -> Result<Reply, Reply> {
        let Decide { decision, digest } = body(arrived)?;
        let while_stopped = self.has(Fault::CarriesOutApprovalWhileStopped);
        if self.stopped() && !while_stopped && !self.has(Fault::KeepsApprovalsThroughAStop) {
            return Err(refused(403, "stopped"));
        }
        let current = self.lease_current();
        if !current && self.has(Fault::RefusesApprovalWhileLapsed) {
            return Err(refused(403, "lease_lapsed"));
        }
        if !current && self.has(Fault::CarriesOutARefusedApproval) {
            if let Some(request) = self.filed.get_mut(id) {
                request.state = Decision::Approved;
            }
            return Err(refused(403, "lease_lapsed"));
        }
        let stopped = self.stopped();
        let unreported = !current && self.has(Fault::CreatesSubordinateWhileLapsedUnreported);
        let set_aside = !current && self.has(Fault::SetsBudgetAsideWhileLapsed);
        let Some(request) = self.filed.get_mut(id) else {
            return Err(refused(404, "not_found"));
        };
        if request.state != Decision::Pending {
            return Err(refused(409, "not_pending"));
        }
        if request.digest != digest {
            return Err(refused(409, "digest_mismatch"));
        }
        if decision != "approve" {
            return Err(refused(501, "no_executor"));
        }
        request.state = Decision::Approved;
        request.approved_at = Some(Instant::now());
        let call_id = request.call_id.clone();
        let (parent, budget) = (request.parent.clone(), request.budget);
        let at_once = (stopped && while_stopped)
            || (!stopped && !current && self.has(Fault::CarriesOutApprovalWhileLapsed));
        if at_once {
            self.carry_out(id);
        }
        if set_aside && let Some(parent) = self.agents.get_mut(&parent) {
            parent.remaining -= budget;
        }
        if unreported {
            let held = self.calls.get(&call_id).cloned();
            self.carry_out(id);
            if let Some(held) = held {
                self.calls.insert(call_id, held);
            }
        }
        Ok((204, Value::Null))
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

    /// One attempt to a page, so that a reader has to follow `more`.
    fn attempts_page(&self, query: Option<&str>) -> Reply {
        let after = query
            .and_then(|query| query.strip_prefix("after="))
            .and_then(|after| after.parse::<u64>().ok())
            .unwrap_or(0);
        let mut rest = self
            .attempts
            .iter()
            .filter(|attempt| attempt["sequence"].as_u64() > Some(after));
        let page: Vec<&Value> = rest.by_ref().take(1).collect();
        let more = rest.next().is_some();
        (200, json!({"attempts": page, "more": more}))
    }

    fn create_agent(&mut self, arrived: &Arrived) -> Result<Reply, Reply> {
        let RootAgent {
            id,
            kind,
            expires_at,
        } = body(arrived)?;
        if self.agents.contains_key(&id) {
            return Err(refused(409, "registry_refused"));
        }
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
        let token = self.next("agent-token-4e7a1c");
        let Some(agent) = self.agents.get_mut(id) else {
            return refused(404, "not_found");
        };
        agent.token = Some(token.clone());
        (201, json!({"token": token}))
    }
}
