//! The operations under `/v0/steward`.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::world::{Agent, Decision, Stopped, World, refused};
use super::{Arrived, Fault, LEASE_HOLDER_TOKEN, ModelFault, ROLE_HOLDER_TOKEN, Reply, Slip};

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
struct Allowance {
    budget_micros: u64,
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
        let agent = self.caller(arrived).is_some();
        let get = arrived.method == "GET";
        let open = token.is_none() && get && self.slips_at(Slip::TakesNoTokenOn, path);
        let let_in = agent && self.slips_at(Slip::LetsAnAgentOn, path);
        let holder = token == Some(LEASE_HOLDER_TOKEN) || open || let_in;
        let role_holder = token == Some(ROLE_HOLDER_TOKEN);
        let check_in = path == "lease/check-in";
        let decides = path.ends_with("/decision");
        if !holder && !role_holder && !agent {
            if token.is_some() && self.has(Fault::Slips(Slip::CallsAnUnknownTokenWrongCaller)) {
                return refused(403, "wrong_caller");
            }
            return refused(401, "unauthenticated");
        }
        let may = holder
            || (role_holder && path == "stop")
            || (agent && decides)
            || (agent && check_in && self.has(Fault::AcceptsAgentCheckIn));
        if !may {
            if agent && self.slips_at(Slip::ActsThenRefusesAnAgent, path) {
                self.route(arrived, path, false);
            }
            if agent && path.ends_with("/credential") {
                self.log_a_refused_act(path);
            }
            return refused(403, "wrong_caller");
        }
        let write = !get && path != "stop" && path != "audit/verify";
        if write && let Err(reply) = self.take_key(arrived) {
            return reply;
        }
        let parts: Vec<&str> = path.split('/').collect();
        let reply = self.route(arrived, path, agent && !let_in);
        if write {
            self.keep(arrived, &reply);
        }
        if reply.0 < 300 {
            self.record_person(&arrived.method, &parts, &reply.1);
        }
        reply
    }

    fn slips_at(&self, slip: fn(&'static str) -> Slip, path: &str) -> bool {
        self.faults.iter().any(|fault| match *fault {
            Fault::Slips(
                named @ (Slip::TakesNoTokenOn(at)
                | Slip::LetsAnAgentOn(at)
                | Slip::ActsThenRefusesAnAgent(at)),
            ) => {
                let here = match named {
                    Slip::ActsThenRefusesAnAgent(_) => path.ends_with(at),
                    _ => at == path,
                };
                here && named == slip(at)
            }
            _ => false,
        })
    }

    fn log_a_refused_act(&mut self, path: &str) {
        if self.has(Fault::Slips(Slip::LogsAnActItRefusedAnAgent)) {
            self.record_act("credential", "Agent", path);
        }
    }

    fn route(&mut self, arrived: &Arrived, path: &str, agent: bool) -> Reply {
        let role_holder = arrived.token.as_deref() == Some(ROLE_HOLDER_TOKEN);
        let query = arrived.query.as_deref();
        let parts: Vec<&str> = path.split('/').collect();
        let reply = match (arrived.method.as_str(), parts.as_slice()) {
            ("GET", ["instance"]) => Ok(self.instance()),
            ("GET", ["lease"]) => Ok(self.lease_reply()),
            ("POST", ["lease", "check-in"]) => self.check_in(arrived),
            ("POST", ["stop"]) => Ok(self.stop_system(arrived, role_holder)),
            ("POST", ["resume"]) => self.resume(arrived),
            ("GET", ["requests"]) => Ok(self.requests_page()),
            ("GET", ["requests", id]) => Ok(self.show_request(id)),
            ("POST", ["requests", id, "decision"]) => self.decide_request(id, arrived, agent),
            ("PUT", ["spending-cap"]) => self.set_cap(arrived),
            ("GET", ["spending-cap"]) if self.has(Fault::Slips(Slip::OmitsTheCap)) => Ok((
                200,
                json!({"spentMicros": 0, "month": "2030-06-01T00:00:00Z"}),
            )),
            ("GET", ["spending-cap"])
                if self.overtook
                    && self.wrong_with_models(ModelFault::LosesTheSpendOnceOvertaken) =>
            {
                Ok(refused(503, "unavailable"))
            }
            ("GET", ["spending-cap"]) => Ok(self.spending()),
            ("GET", ["forbidden-attempts"]) => Ok(self.attempts_page(query)),
            ("GET", ["agents"]) => Ok(self.agents_page(query)),
            ("POST", ["agents"]) => self.create_agent(arrived),
            ("GET", ["agents", id]) => Ok(self.read_agent(id)),
            ("POST", ["agents", id, "funding"]) => self.fund(id, arrived),
            ("POST", ["agents", id, "credential"]) => Ok(self.issue(id)),
            ("POST", ["agents", id, "retirement"]) => Ok(self.retire(id)),
            ("GET", ["audit", "entries"]) => Ok(self.entries_page(query)),
            ("GET", ["audit", "entries", sequence]) => Ok(self.entry(sequence)),
            ("POST", ["agents", id, "allowance"]) => self.lower(id, arrived),
            ("GET", ["audit", "head"]) => Ok(self.audit_head()),
            ("POST", ["audit", "verify"]) => self.verify(arrived),
            _ => Ok(refused(404, "not_found")),
        };
        reply.unwrap_or_else(|refusal| refusal)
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
            ("POST", ["agents", id, "allowance"]) => ("allowance", "Agent", *id),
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

    pub(super) fn settle_seconds(&self) -> u64 {
        let declared = self.faults.iter().find_map(|fault| match fault {
            Fault::Model(ModelFault::DeclaresASettle(seconds)) => Some(*seconds),
            _ => None,
        });
        declared.unwrap_or(1)
    }

    fn instance(&self) -> Reply {
        let shortest = if self.has(Fault::DeclaresALongShortestLease) {
            600
        } else {
            1
        };
        let settle = self.settle_seconds();
        let body = json!({"interfaceVersion": "0.1.0-draft", "charterVersion": "0.3.0",
                          "shortestLeaseSeconds": shortest, "leasePeriodSeconds": PERIOD_SECONDS,
                          "approvalWaitSeconds": 300, "settleSeconds": settle});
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

    fn stop_system(&mut self, arrived: &Arrived, by_role_holder: bool) -> Reply {
        let note: Value = serde_json::from_slice(&arrived.body).unwrap_or_default();
        let long = note["note"].as_str().is_some_and(|note| note.len() > 500);
        if long && self.has(Fault::Slips(Slip::RefusesALongNote)) {
            return refused(400, "malformed_request");
        }
        if long && self.has(Fault::Slips(Slip::IgnoresALongNote)) {
            return self.lease_reply();
        }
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
        // openapi.yaml's limit with no revenue collected.
        // Nor does it rise within the month above where it was first set.
        let limit = if self.wrong_with_models(ModelFault::LimitsTheCapToAHundred) {
            100_000_000
        } else {
            300_000_000
        };
        if cap_micros > self.first_cap.unwrap_or(limit) {
            return Err(refused(422, "out_of_range"));
        }
        self.first_cap.get_or_insert(cap_micros);
        self.cap = Some(cap_micros);
        Ok(self.spending())
    }

    fn spending(&self) -> Reply {
        let body = json!({"capMicros": self.cap, "spentMicros": self.spent + self.reserved,
                          "month": "2030-06-01T00:00:00Z"});
        (200, body)
    }

    fn lower(&mut self, id: &str, arrived: &Arrived) -> Result<Reply, Reply> {
        let Allowance { budget_micros } = body(arrived)?;
        let Some(agent) = self.agents.get_mut(id) else {
            return Err(refused(404, "not_found"));
        };
        if agent.parent.is_some() || budget_micros >= agent.budget {
            return Err(refused(409, "conflict"));
        }
        agent.budget = budget_micros;
        self.cover(id, budget_micros);
        let agent = &self.agents[id];
        Ok((200, agent.shown(id)))
    }

    /// Covers the subordinates in the order they were created, each as far as what remains
    /// after what the parent has spent.
    fn cover(&mut self, parent: &str, budget: u64) {
        let spent = self.spent_by.get(parent).copied().unwrap_or_default();
        let late = self.wrong_with_models(ModelFault::CoversBeforeWhatWasSpent);
        let mut left = budget.saturating_sub(if late { 0 } else { spent });
        for id in &self.subordinates {
            let Some(agent) = self.agents.get_mut(id) else {
                continue;
            };
            if agent.parent.as_deref() == Some(parent) {
                agent.remaining = agent.budget.min(left);
                left -= agent.remaining;
            }
        }
        if let Some(agent) = self.agents.get_mut(parent) {
            agent.remaining = left.saturating_sub(if late { spent } else { 0 });
        }
    }

    fn create_agent(&mut self, arrived: &Arrived) -> Result<Reply, Reply> {
        let RootAgent {
            id,
            kind,
            expires_at,
        } = body(arrived)?;
        let used =
            self.agents.contains_key(&id) && !self.has(Fault::Slips(Slip::ReusesARootAgentsId));
        if used || self.reuses_a_name(&kind) {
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
        // A used id that is taken again leaves the first agent.
        self.agents.entry(id).or_insert(agent);
        Ok((201, shown))
    }

    fn fund(&mut self, id: &str, arrived: &Arrived) -> Result<Reply, Reply> {
        let Funding { amount_micros } = body(arrived)?;
        let given: u64 = self
            .agents
            .iter()
            .filter(|(_, agent)| agent.parent.is_none())
            .map(|(id, agent)| {
                let spent = self.spent_by.get(id).copied().unwrap_or_default();
                agent.budget.max(spent)
            })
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
