//! `listForbiddenAttempts`, `readAgent`, `listAgents` and `listKinds`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::world::{Decision, World, refused};
use super::{Fault, Reply};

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
        match self.agent_shown(id) {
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

    /// The kinds of the agents that may act, one to a page.
    pub(super) fn kinds_page(&self, query: Option<&str>) -> Reply {
        let mut kinds: BTreeMap<String, Value> = self
            .agents
            .values()
            .filter(|agent| agent.status == "active")
            .map(|agent| {
                let name = agent.kind["name"].as_str().unwrap_or_default();
                (name.to_owned(), agent.kind.clone())
            })
            .collect();
        for name in &self.listed_kinds {
            kinds.insert(name.clone(), json!({"name": name, "actions": []}));
        }
        let after = after(query).to_owned();
        let mut rest = kinds
            .into_iter()
            .filter(|(name, _)| *name > after)
            .map(|(_, kind)| kind);
        let page: Vec<Value> = rest.by_ref().take(1).collect();
        let more = rest.next().is_some();
        (200, json!({"kinds": page, "more": more}))
    }
}
