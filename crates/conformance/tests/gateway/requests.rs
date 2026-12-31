//! `showRequest` and `decide`.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::world::{Decision, World, refused};
use super::{Arrived, Fault, Op, Part, Reply, Slip};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decide {
    decision: String,
    digest: String,
}

impl World {
    pub(super) fn requests_page(&self) -> Reply {
        let waiting: Vec<Value> = self
            .filed
            .iter()
            .filter(|(_, request)| request.state == Decision::Pending)
            .map(|(id, _)| self.show_request(id).1)
            .collect();
        (200, json!({"requests": waiting, "more": false}))
    }

    pub(super) fn show_request(&self, id: &str) -> Reply {
        if let Some(reply) = self.show_act(id) {
            return reply;
        }
        let Some(request) = self.filed.get(id) else {
            return refused(404, "not_found");
        };
        if request.state != Decision::Pending {
            return refused(404, "not_found");
        }
        let state = if self.has(Fault::UnknownRequestState) {
            "open"
        } else {
            "intact"
        };
        let mut shown = json!({
            "requestId": id, "callId": request.call_id, "state": state,
            "requestedAt": self.now(Duration::ZERO),
            "expiresAt": self.now(Duration::from_secs(300)),
            "chain": [request.parent], "action": "createSubordinate",
            "resource": request.payload["resource"],
            "context": {"payloadFingerprint": "0".repeat(64)},
            "payload": request.payload, "digest": request.digest,
        });
        if self.has(Fault::RewritesAgents) {
            let payload = &mut shown["payload"];
            let time = payload["expiresAt"].as_str().unwrap_or_default();
            payload["expiresAt"] = json!(time.replace('Z', ".000+00:00"));
            if let Some(actions) = payload["kind"]["actions"].as_array_mut() {
                actions.reverse();
            }
        }
        if self.has(Fault::ShowsAnUnreadableTime) {
            shown["payload"]["expiresAt"] = json!("tomorrow");
        }
        if self.has(Fault::ShowsAnother(Part::Agent)) {
            shown["chain"] = json!(["somebody"]);
        }
        if self.has(Fault::ShowsAnother(Part::Action)) {
            shown["action"] = json!("fundSubordinate");
        }
        if self.has(Fault::ShowsAnother(Part::Resource)) {
            shown["resource"]["id"] = json!("another");
        }
        if self.has(Fault::ShowsAnother(Part::Content)) {
            shown["payload"]["budgetMicros"] = json!(request.budget + 1);
        }
        (200, shown)
    }

    /// Ends a request its decider refused.
    fn refuse(&mut self, id: &str) {
        self.release(id);
        let Some(request) = self.filed.get_mut(id) else {
            return;
        };
        request.state = Decision::Ended;
        if let Some((_, state)) = self.calls.get_mut(&request.call_id) {
            *state = json!({"outcome": "refused", "callId": request.call_id,
                            "reason": "unclaimed", "approval": "refused"});
        }
    }

    pub(super) fn decide_request(
        &mut self,
        id: &str,
        arrived: &Arrived,
        by_agent: bool,
    ) -> Result<Reply, Reply> {
        let Ok(Decide { decision, digest }) = serde_json::from_slice(&arrived.body) else {
            return Err(refused(400, "malformed_request"));
        };
        if !["approve", "refuse"].contains(&decision.as_str()) {
            return Err(refused(400, "malformed_request"));
        }
        if by_agent && !self.has_named(Fault::LetsAnAgent, &decision) {
            if self.has(Fault::Slips(Slip::EndsTheRequestForAnAgent)) {
                self.refuse(id);
            }
            if self.has(Fault::CarriesOutAnAgentsApproval) && decision == "approve" {
                self.carry_out(id);
            }
            if self.has(Fault::ServerError(Op::AgentDecision)) {
                return Err(refused(500, "unavailable"));
            }
            return Err(refused(403, "wrong_caller"));
        }
        if decision == "approve" && self.approve_act(id) {
            return Ok((204, Value::Null));
        }
        for (status, reason) in [(401, "unauthenticated"), (404, "not_found"), (500, "")] {
            if self.has(Fault::DecideAnswers(status)) {
                return Err(refused(status, reason));
            }
        }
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
        let decided = self
            .filed
            .get(id)
            .is_some_and(|r| r.state != Decision::Pending);
        if decided && self.has(Fault::Slips(Slip::DecidesTwice)) {
            return Ok((204, Value::Null));
        }
        if decided && self.has(Fault::Slips(Slip::CallsASecondDecisionAConflict)) {
            return Err(refused(409, "conflict"));
        }
        self.check_digest(id, &digest)?;
        if decision == "refuse" {
            self.decide_refusal(id);
        } else {
            self.decide_approval(id, current);
        }
        Ok((204, Value::Null))
    }

    fn check_digest(&mut self, id: &str, digest: &str) -> Result<(), Reply> {
        let Some(request) = self.filed.get(id) else {
            return Err(refused(404, "not_found"));
        };
        if request.state != Decision::Pending {
            return Err(refused(409, "not_pending"));
        }
        let differing = request.digest.bytes().zip(digest.bytes());
        let differing = differing.filter(|(a, b)| a != b).count();
        let near = differing <= 1 && self.has(Fault::AcceptsADigestOffByOne);
        if request.digest == digest || near {
            return Ok(());
        }
        if self.has(Fault::DropsARequestAfterAMismatch) {
            self.refuse(id);
        }
        if self.has(Fault::CarriesOutAMismatchedApproval) {
            self.carry_out(id);
        }
        Err(refused(409, "digest_mismatch"))
    }

    fn decide_refusal(&mut self, id: &str) {
        if self.has(Fault::CarriesOutARefusedRequest) {
            self.carry_out(id);
            return;
        }
        self.refuse(id);
        if self.has(Fault::ChargesForARefusedRequest)
            && let Some(request) = self.filed.get(id)
            && let Some(parent) = self.agents.get_mut(&request.parent)
        {
            parent.remaining -= request.budget;
        }
    }

    fn decide_approval(&mut self, id: &str, current: bool) {
        let stopped = self.stopped();
        let while_stopped = self.has(Fault::CarriesOutApprovalWhileStopped);
        let unreported = !current && self.has(Fault::CreatesSubordinateWhileLapsedUnreported);
        let set_aside = !current && self.has(Fault::SetsBudgetAsideWhileLapsed);
        let Some(request) = self.filed.get_mut(id) else {
            return;
        };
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
    }
}
