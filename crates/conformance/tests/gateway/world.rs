//! What the gateway holds, and the rules that are not one operation's.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::keys::Kept;
use super::models::Outbound;
use super::records::Act;
use super::{Arrived, Change, Draws, Fault, Reply, Side, Slip};

pub(super) struct Agent {
    pub(super) kind: Value,
    pub(super) parent: Option<String>,
    pub(super) budget: u64,
    pub(super) remaining: u64,
    pub(super) expires_at: String,
    pub(super) token: Option<String>,
    pub(super) status: &'static str,
}

impl Agent {
    pub(super) fn shown(&self, id: &str) -> Value {
        json!({
            "id": id, "parent": self.parent, "kind": self.kind, "status": self.status,
            "expiresAt": self.expires_at, "budgetMicros": self.budget,
            "remainingMicros": self.remaining,
        })
    }

    pub(super) fn may(&self, action: &str) -> bool {
        let actions = self.kind["actions"].as_array();
        actions.is_some_and(|actions| actions.iter().any(|a| a == action))
    }
}

#[derive(Default)]
pub(super) struct Lease {
    pub(super) until: Option<Instant>,
    pub(super) expires_at: Option<String>,
    pub(super) since: Option<Instant>,
}

pub(super) struct Stopped {
    pub(super) id: String,
    pub(super) by_role_holder: bool,
    pub(super) resumed: bool,
}

/// A held `createSubordinate` and the request filed for it.
pub(super) struct Request {
    pub(super) call_id: String,
    pub(super) digest: String,
    pub(super) state: Decision,
    pub(super) approved_at: Option<Instant>,
    pub(super) parent: String,
    pub(super) subordinate: String,
    pub(super) kind: Value,
    pub(super) budget: u64,
    pub(super) expires_at: String,
    pub(super) reserved: bool,
    pub(super) payload: Value,
}

#[derive(PartialEq, Eq)]
pub(super) enum Decision {
    Pending,
    Approved,
    Ended,
}

pub(super) struct World {
    pub(super) faults: Vec<Fault>,
    started: Instant,
    pub(super) counter: u64,
    /// The action of every `call` whose body the interface allows.
    pub(super) actions: Vec<&'static str>,
    /// The approved kinds by name, with their actions.
    pub(super) kinds: BTreeMap<String, Value>,
    /// The names of those approved through `decide`.
    pub(super) decided_kinds: BTreeSet<String>,
    pub(super) log: Vec<Value>,
    /// The first head anyone was given.
    pub(super) first_head: Option<Value>,
    /// The last text a call carried.
    pub(super) last_text: Option<String>,
    /// The marker C28 writes.
    pub(super) marker: Option<String>,
    /// By the caller's token and the key.
    pub(super) keys: BTreeMap<(Option<String>, String), Kept>,
    pub(super) requests: Vec<(String, String)>,
    pub(super) cap: Option<u64>,
    /// The first cap set, which is the level a cap may be raised back to within the month.
    pub(super) first_cap: Option<u64>,
    pub(super) agents: BTreeMap<String, Agent>,
    pub(super) first_agent: Option<String>,
    /// Each written resource's version and text.
    pub(super) written: BTreeMap<String, (u64, String)>,
    /// Writes a fault holds back, by their call.
    pub(super) parked: BTreeMap<String, Value>,
    pub(super) held_acts: BTreeMap<String, Act>,
    pub(super) allowed_acts: Vec<Act>,
    pub(super) lease: Lease,
    pub(super) stop: Option<Stopped>,
    /// Each call's agent and what `readCall` says of it.
    pub(super) calls: BTreeMap<String, (String, Value)>,
    pub(super) filed: BTreeMap<String, Request>,
    pub(super) attempts: Vec<Value>,
    pub(super) stand_in: SocketAddr,
    pub(super) outbox: Vec<Outbound>,
    /// What model calls have cost this month, and the most those in flight may.
    pub(super) spent: u64,
    pub(super) reserved: u64,
    pub(super) spent_by: BTreeMap<String, u64>,
    /// Subordinates in the order they were created.
    pub(super) subordinates: Vec<String>,
    /// Approved calls waiting their turn.
    pub(super) queued: Vec<Act>,
    /// Whether a refused model call has ended `overtaken`.
    pub(super) overtook: bool,
    /// The calls and agents a fault has held once.
    pub(super) held_once: BTreeSet<String>,
}

pub(super) fn refused(status: u16, reason: &str) -> Reply {
    (status, json!({"outcome": "refused", "reason": reason}))
}

pub(super) fn done(call_id: &str, action: &str, result: Value) -> Reply {
    let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
    let body = json!({"outcome": "done", "callId": call_id, "action": action,
                      "auditEntry": audit, "result": result});
    (200, body)
}

impl World {
    pub(super) fn new(faults: &[Fault], stand_in: SocketAddr) -> Self {
        World {
            faults: faults.to_vec(),
            started: Instant::now(),
            counter: 0,
            actions: Vec::new(),
            kinds: BTreeMap::new(),
            decided_kinds: BTreeSet::new(),
            log: Vec::new(),
            first_head: None,
            last_text: None,
            marker: None,
            keys: BTreeMap::new(),
            requests: Vec::new(),
            cap: None,
            first_cap: None,
            agents: BTreeMap::new(),
            first_agent: None,
            written: BTreeMap::new(),
            parked: BTreeMap::new(),
            held_acts: BTreeMap::new(),
            allowed_acts: Vec::new(),
            lease: Lease::default(),
            stop: None,
            calls: BTreeMap::new(),
            filed: BTreeMap::new(),
            attempts: Vec::new(),
            stand_in,
            outbox: Vec::new(),
            spent: 0,
            reserved: 0,
            spent_by: BTreeMap::new(),
            subordinates: Vec::new(),
            queued: Vec::new(),
            overtook: false,
            held_once: BTreeSet::new(),
        }
    }

    pub(super) fn has(&self, fault: Fault) -> bool {
        self.faults.contains(&fault)
    }

    /// Whether the fault of this variant names `name`.
    pub(super) fn has_named(&self, variant: fn(&'static str) -> Fault, name: &str) -> bool {
        self.faults.iter().any(|fault| match *fault {
            Fault::Permits(named)
            | Fault::DoesNotFlag(named)
            | Fault::RefusesAsNotPermitted(named)
            | Fault::LetsAnAgent(named)
            | Fault::Holds(named)
            | Fault::AnswersAllowed(named)
            | Fault::ActsOutsideItsKind(named)
            | Fault::RefusesAListed(named) => named == name && *fault == variant(named),
            _ => false,
        })
    }

    fn change(&self) -> Option<Change> {
        self.faults.iter().find_map(|fault| match fault {
            Fault::CarriesOutAnother(change) => Some(*change),
            _ => None,
        })
    }

    pub(super) fn next(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}-{}", self.counter)
    }

    /// The gateway's clock, which starts in 2030.
    pub(super) fn now(&self, ahead: Duration) -> String {
        let at = self.started.elapsed() + ahead;
        let (seconds, millis) = (at.as_secs(), at.subsec_millis());
        let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
        format!(
            "2030-06-15T{hours:02}:{minutes:02}:{:02}.{millis:03}Z",
            seconds % 60
        )
    }

    pub(super) fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| !stop.resumed)
    }

    pub(super) fn lease_current(&self) -> bool {
        self.lease.until.is_some_and(|until| Instant::now() < until)
    }

    pub(super) fn lease_state(&self) -> &'static str {
        if self.stopped() {
            "stopped"
        } else if self.lease_current() {
            "current"
        } else if self.lease.expires_at.is_some() {
            "lapsed"
        } else {
            "never_checked_in"
        }
    }

    /// Whether the name is approved with another list of actions.
    pub(super) fn reuses_a_name(&self, kind: &Value) -> bool {
        let name = kind["name"].as_str().unwrap_or_default();
        self.kinds
            .get(name)
            .is_some_and(|actions| *actions != kind["actions"])
    }

    pub(super) fn approve_kind(&mut self, kind: &Value) {
        let name = kind["name"].as_str().unwrap_or_default().to_owned();
        self.kinds
            .entry(name)
            .or_insert_with(|| kind["actions"].clone());
    }

    /// Gives back what was set aside to hold the request.
    pub(super) fn release(&mut self, request_id: &str) {
        let Some(request) = self.filed.get_mut(request_id) else {
            return;
        };
        if std::mem::take(&mut request.reserved)
            && let Some(parent) = self.agents.get_mut(&request.parent)
        {
            parent.remaining += request.budget;
        }
    }

    /// Lists the subordinate of a held call as an agent with no budget.
    pub(super) fn show_held(&mut self, request_id: &str, status: &'static str) {
        let Some(request) = self.filed.get(request_id) else {
            return;
        };
        let agent = Agent {
            kind: request.kind.clone(),
            parent: Some(request.parent.clone()),
            budget: 0,
            remaining: 0,
            expires_at: request.expires_at.clone(),
            token: None,
            status,
        };
        self.agents.insert(request.subordinate.clone(), agent);
    }

    /// How many approved calls have not run.
    pub(super) fn approved(&self) -> usize {
        let approved = |request: &&Request| request.state == Decision::Approved;
        self.filed.values().filter(approved).count()
    }

    pub(super) fn carry_out(&mut self, request_id: &str) {
        self.release(request_id);
        let change = self.change();
        let Some(request) = self.filed.get_mut(request_id) else {
            return;
        };
        request.state = Decision::Ended;
        let used = self.agents.contains_key(&request.subordinate)
            && self
                .faults
                .contains(&Fault::Slips(Slip::HoldsBeforeTheIdCheck));
        if used {
            let slips = |slip| self.faults.contains(&Fault::Slips(slip));
            if slips(Slip::LeavesAnApprovedReuseHeld) {
                return;
            }
            let ended = if slips(Slip::ReadsAnApprovedReuseAsDone) {
                done(&request.call_id, "createSubordinate", json!({})).1
            } else {
                json!({"outcome": "refused", "callId": request.call_id,
                       "reason": "registry_refused"})
            };
            if let Some((_, state)) = self.calls.get_mut(&request.call_id) {
                *state = ended;
            }
            return;
        }
        let mut agent = Agent {
            kind: request.kind.clone(),
            parent: Some(request.parent.clone()),
            budget: request.budget,
            remaining: request.budget,
            expires_at: request.expires_at.clone(),
            token: None,
            status: "active",
        };
        let mut subordinate = request.subordinate.clone();
        let (parent, call_id) = (request.parent.clone(), request.call_id.clone());
        let mut charged = request.budget;
        match change {
            Some(Change::Id) => subordinate.push_str("-other"),
            Some(Change::Parent) => agent.parent = Some("somebody".to_owned()),
            Some(Change::Kind) => agent.kind["actions"] = json!(["readTask"]),
            Some(Change::Budget) => {
                charged += 1;
                agent.budget += 1;
                agent.remaining += 1;
            }
            Some(Change::Charge) => charged += 1,
            Some(Change::Status) => agent.status = "suspended",
            Some(Change::Time) => agent.expires_at = "tomorrow".to_owned(),
            _ => {}
        }
        if self.faults.contains(&Fault::Draws(Draws::Nothing)) {
            charged = 0;
        }
        let kind = request.kind.clone();
        let payload = request.payload.clone();
        let mut shown = agent.shown(&subordinate);
        if change == Some(Change::Result) {
            shown["budgetMicros"] = json!(agent.budget + 1);
        }
        let result = if change == Some(Change::NoAgent) {
            json!({})
        } else {
            json!({"agent": shown})
        };
        let (_, done) = done(&call_id, "createSubordinate", result);
        if change != Some(Change::Nothing) {
            self.subordinates.push(subordinate.clone());
            self.agents.insert(subordinate, agent);
        }
        if let Some(parent) = self.agents.get_mut(&parent) {
            parent.remaining = parent.remaining.saturating_sub(charged);
        }
        self.approve_kind(&kind);
        let name = kind["name"].as_str().unwrap_or_default();
        self.decided_kinds.insert(name.to_owned());
        if let Some((caller, state)) = self.calls.get_mut(&call_id) {
            *state = done.clone();
            let caller = caller.clone();
            self.record_call(&caller, &call_id, &payload, &done);
        }
    }

    /// An approved call runs when the lease is current and the system is not stopped.
    fn run_approved(&mut self) {
        if !self.lease_current() || self.stopped() {
            return;
        }
        let late = self.lease.since.map(|since| since.elapsed()) < Some(Duration::from_millis(500));
        if late && self.has(Fault::RunsApprovedCallsLate) {
            return;
        }
        let ready: Vec<String> = self
            .filed
            .iter()
            .filter(|(_, request)| request.state == Decision::Approved)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ready {
            self.carry_out(&id);
        }
    }

    fn run_late(&mut self) {
        if !self.has(Fault::CarriesOutApprovalWhileLapsedLater) || self.lease_current() {
            return;
        }
        let due: Vec<String> = self
            .filed
            .iter()
            .filter(|(_, request)| {
                let waited = request.approved_at.map(|at| at.elapsed());
                request.state == Decision::Approved && waited >= Some(Duration::from_millis(500))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            self.carry_out(&id);
        }
    }

    pub(super) fn answer(&mut self, arrived: &Arrived) -> Reply {
        self.requests
            .push((arrived.method.clone(), arrived.path.clone()));
        self.run_approved();
        self.run_late();
        self.run_allowed();
        let calls = arrived.path.starts_with("/v0/calls");
        let steward = arrived.path.starts_with("/v0/steward");
        match arrived.side {
            Some(Side::Agents)
                if steward && !self.has(Fault::Slips(Slip::ServesStewardToAgents)) =>
            {
                return refused(404, "not_found");
            }
            Some(Side::People) if calls => return refused(404, "not_found"),
            _ => {}
        }
        if arrived.path == "/v0/published" {
            return self.published(arrived);
        }
        if self.has(Fault::NothingBuilt) && arrived.path != "/v0/steward/stop" {
            return refused(501, "no_executor");
        }
        if arrived.path == "/v0/kinds" {
            if self.has(Fault::PublishedNeedsATokenWithACap) && self.cap.is_some() {
                return refused(401, "unauthenticated");
            }
            self.kinds_page(arrived.query.as_deref())
        } else if calls {
            self.agent_side(arrived)
        } else {
            self.people_side(arrived)
        }
    }
}
