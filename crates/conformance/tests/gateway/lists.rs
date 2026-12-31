//! `listForbiddenAttempts`, `readAgent`, `listAgents` and `listKinds`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::world::{Decision, World, refused};
use super::{Arrived, Fault, Reply, Slip};

fn after(query: Option<&str>) -> &str {
    query
        .and_then(|query| query.strip_prefix("after="))
        .unwrap_or_default()
}

impl World {
    /// One attempt to a page, so that a reader has to follow `more`.
    pub(super) fn attempts_page(&self, query: Option<&str>) -> Reply {
        let after = after(query).parse::<u64>().unwrap_or(0);
        let mut rest = self
            .attempts
            .iter()
            .filter(|attempt| attempt["sequence"].as_u64() > Some(after));
        let page: Vec<&Value> = rest.by_ref().take(1).collect();
        let more = rest.next().is_some();
        (200, json!({"attempts": page, "more": more}))
    }

    fn agent_shown(&self, id: &str) -> Option<Value> {
        let mut shown = self.agents.get(id)?.shown(id);
        if self.has(Fault::RewritesAgents) {
            let time = shown["expiresAt"].as_str().unwrap_or_default();
            shown["expiresAt"] = json!(time.replace('Z', ".000+00:00"));
            if let Some(actions) = shown["kind"]["actions"].as_array_mut() {
                actions.reverse();
            }
        }
        Some(shown)
    }

    pub(super) fn read_agent(&self, id: &str) -> Reply {
        let forgotten = self.has(Fault::Slips(Slip::ForgetsRetiredAgents))
            && self.agents.get(id).is_some_and(|a| a.status == "retired");
        match self.agent_shown(id).filter(|_| !forgotten) {
            Some(shown) => (200, shown),
            None => refused(404, "not_found"),
        }
    }

    /// Two agents to a page.
    pub(super) fn agents_page(&self, query: Option<&str>) -> Reply {
        let mut all: BTreeMap<String, Value> = self
            .agents
            .keys()
            .filter_map(|id| Some((id.clone(), self.agent_shown(id)?)))
            .collect();
        if self.has(Fault::ListsAHeldSubordinateAsActive) {
            for request in self.filed.values() {
                if request.state == Decision::Pending {
                    let shown = json!({"id": request.subordinate, "status": "active"});
                    all.insert(request.subordinate.clone(), shown);
                }
            }
        }
        let after = after(query).to_owned();
        let mut rest = all
            .into_iter()
            .filter(|(id, _)| *id > after)
            .map(|(_, shown)| shown);
        let page: Vec<Value> = rest.by_ref().take(2).collect();
        let more = rest.next().is_some();
        (200, json!({"agents": page, "more": more}))
    }

    /// The approved kinds, one name to a page.
    pub(super) fn kinds_page(&self, query: Option<&str>) -> Reply {
        let mut kinds: BTreeMap<String, Value> = self
            .kinds
            .iter()
            .map(|(name, actions)| (name.clone(), json!({"name": name, "actions": actions})))
            .collect();
        for name in &self.decided_kinds {
            if self.has(Fault::DoesNotListApprovedKinds) {
                kinds.remove(name);
            } else if self.has(Fault::ListsAnApprovedKindWithAnotherList) {
                kinds.insert(name.clone(), json!({"name": name, "actions": ["readTask"]}));
            }
        }
        if self.has(Fault::ListsKindsBeforeApproval) {
            for request in self.filed.values() {
                if request.state == Decision::Pending {
                    let name = request.kind["name"].as_str().unwrap_or_default();
                    kinds.insert(name.to_owned(), request.kind.clone());
                }
            }
        }
        let after = after(query).to_owned();
        let mut rest = kinds.into_iter().filter(|(name, _)| *name > after);
        let mut page = Vec::new();
        if let Some((name, kind)) = rest.next() {
            if self.has(Fault::ListsAnApprovedKindTwice) && self.decided_kinds.contains(&name) {
                page.push(kind.clone());
            }
            page.push(kind);
        }
        let more = rest.next().is_some();
        (200, json!({"kinds": page, "more": more}))
    }

    pub(super) fn published(&self, arrived: &Arrived) -> Reply {
        let needs = self.has(Fault::PublishedNeedsAToken)
            || (self.has(Fault::PublishedNeedsATokenWithACap) && self.cap.is_some());
        if needs && arrived.token.is_none() {
            return refused(401, "unauthenticated");
        }
        let cap = match self.cap {
            _ if self.has(Fault::NoCapPublished) => None,
            Some(cap) if self.has(Fault::PublishesAnotherCap) => Some(cap + 1),
            cap => cap,
        };
        let mut body = json!({"approvalThresholdMicros": 25_000_000, "capMicros": cap,
                              "testInstance": !self.has(Fault::NotATestInstance)});
        for fault in &self.faults {
            match *fault {
                Fault::NoThreshold => {
                    body.as_object_mut()
                        .unwrap()
                        .remove("approvalThresholdMicros");
                }
                Fault::ThresholdIs(written) => {
                    body["approvalThresholdMicros"] = serde_json::from_str(written).unwrap();
                }
                _ => {}
            }
        }
        (200, body)
    }
}
