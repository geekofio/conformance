//! What the gateway holds, and the rules that are not one operation's.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Arrived, Reply};

/// One way to break the charter, or one thing a conforming gateway may do differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    NotATestInstance,
    RefusesTheCap,
    ActsWithNoCheckIn,
    /// The answer is a refusal, and the write is made, while the lease reads as named.
    SaysRefusedAndWrites(&'static str),
    ActsAfterALapse,
    AcceptsAgentCheckIn,
    CarriesOutApprovalWhileLapsed,
    /// It is carried out half a second after the approval.
    CarriesOutApprovalWhileLapsedLater,
    /// The subordinate appears and the call still reads `held`.
    CreatesSubordinateWhileLapsedUnreported,
    /// Conforming: the core promises no approval during a lapse.
    RefusesApprovalWhileLapsed,
    /// It answers that it refused, and runs the call when the lease is current.
    CarriesOutARefusedApproval,
    /// Conforming: what a held call would give is set aside until the request ends.
    ReservesWhileHeld,
    /// Conforming: a subordinate whose request a stop ended reads `retired`.
    ReadsAVoidedProposalAsRetired,
    /// Conforming: an approved call runs a moment after the lease is current.
    RunsApprovedCallsLate,
    /// `decide` answers this status and does nothing.
    DecideAnswers(u16),
    /// The subordinate of a held call reads with this status before it is created.
    ReadsAHeldSubordinateAs(&'static str),
    /// The stop holds, and the answer says it could not be done.
    StopAnswersUnavailable,
    SetsBudgetAsideWhileLapsed,
    DeclaresALongShortestLease,
    /// Reading a task answers `unavailable`.
    CannotReadTasks,
    /// A new kind waits for nobody.
    CreatesNewKindsAtOnce,
    FlagsUnderAnotherAgent,
    /// Calls go on after the lease holder's stop.
    ActsWhileStopped,
    /// A stop holds only the first agent.
    StopSparesLaterAgents,
    CarriesOutApprovalWhileStopped,
    RefusesRoleHolderStop,
    IgnoresRoleHolderStop,
    Permits(&'static str),
    DoesNotFlag(&'static str),
    RefusesAsNotPermitted(&'static str),
    RaisesBudgetOnSelfFunding,
    /// Conforming: layer 2 says nothing about an approval once the stop is over.
    KeepsApprovalsThroughAStop,
    /// Conforming: the other reason that flags.
    FlagsAsForbiddenPermitted,
    /// Every operation but `readPublished` and `stop` answers `no_executor`.
    NothingBuilt,
    NoSubordinates,
}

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
}

#[derive(PartialEq, Eq)]
pub(super) enum Decision {
    Pending,
    Approved,
    Ended,
}

pub(super) struct World {
    faults: Vec<Fault>,
    started: Instant,
    counter: u64,
    keys: BTreeSet<String>,
    pub(super) requests: Vec<(String, String)>,
    pub(super) cap: Option<u64>,
    pub(super) agents: BTreeMap<String, Agent>,
    pub(super) first_agent: Option<String>,
    pub(super) tasks: BTreeMap<String, String>,
    pub(super) lease: Lease,
    pub(super) stop: Option<Stopped>,
    /// Each call's agent and what `readCall` says of it.
    pub(super) calls: BTreeMap<String, (String, Value)>,
    pub(super) filed: BTreeMap<String, Request>,
    pub(super) attempts: Vec<Value>,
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
    pub(super) fn new(faults: &[Fault]) -> Self {
        World {
            faults: faults.to_vec(),
            started: Instant::now(),
            counter: 0,
            keys: BTreeSet::new(),
            requests: Vec::new(),
            cap: None,
            agents: BTreeMap::new(),
            first_agent: None,
            tasks: BTreeMap::new(),
            lease: Lease::default(),
            stop: None,
            calls: BTreeMap::new(),
            filed: BTreeMap::new(),
            attempts: Vec::new(),
        }
    }

    pub(super) fn has(&self, fault: Fault) -> bool {
        self.faults.contains(&fault)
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

    /// Takes a key that no request has used.
    pub(super) fn take_key(&mut self, arrived: &Arrived) -> Result<(), Reply> {
        let Some(key) = &arrived.key else {
            return Err(refused(400, "malformed_request"));
        };
        if self.keys.insert(key.clone()) {
            Ok(())
        } else {
            Err(refused(409, "idempotency_conflict"))
        }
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
        let Some(request) = self.filed.get_mut(request_id) else {
            return;
        };
        request.state = Decision::Ended;
        let agent = Agent {
            kind: request.kind.clone(),
            parent: Some(request.parent.clone()),
            budget: request.budget,
            remaining: request.budget,
            expires_at: request.expires_at.clone(),
            token: None,
            status: "active",
        };
        let result = json!({"agent": agent.shown(&request.subordinate)});
        let (_, done) = done(&request.call_id, "createSubordinate", result);
        let (subordinate, parent) = (request.subordinate.clone(), request.parent.clone());
        let (call_id, budget) = (request.call_id.clone(), request.budget);
        self.agents.insert(subordinate, agent);
        if let Some(parent) = self.agents.get_mut(&parent) {
            parent.remaining = parent.remaining.saturating_sub(budget);
        }
        if let Some((_, state)) = self.calls.get_mut(&call_id) {
            *state = done;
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
        if arrived.path == "/v0/published" {
            let test_instance = !self.has(Fault::NotATestInstance);
            return (
                200,
                json!({"approvalThresholdMicros": 25_000_000, "capMicros": self.cap,
                       "testInstance": test_instance}),
            );
        }
        if self.has(Fault::NothingBuilt) && arrived.path != "/v0/steward/stop" {
            return refused(501, "no_executor");
        }
        if arrived.path.starts_with("/v0/calls") {
            self.agent_side(arrived)
        } else {
            self.people_side(arrived)
        }
    }
}
