use std::cell::RefCell;
use std::fmt;
use std::future::poll_fn;
use std::net::TcpListener;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::task::Poll;
use std::time::Duration;

use crate::cases::Fixture;
use crate::client::{BaseUrl, HttpClient};
use crate::context::{Context, Record};
use crate::credentials::{Credentials, Role, Secret};
use crate::guard;
use crate::model::{
    Effect, List, Phase, Registry, RequestLine, Status, Stop, StopKind, Test, TestFn,
};
use crate::redact::Redactor;
use crate::report::{Gap, Outcome, Report, TestResult};
use crate::stand_in::StandIn;

const REASON_CHARS: usize = 500;
const ONE_URL: &str = "needs an agents' base URL and a people's base URL that differ";
const NO_STAND_IN: &str = "no address for the model stand-in was given";

/// Takes one log line at a time, already redacted.
pub type LogSink = Box<dyn Fn(&str)>;

pub struct Config {
    /// Where agents call.
    pub agents: BaseUrl,
    /// Where people call. It may be the same as `agents`.
    pub people: BaseUrl,
    pub lists: Vec<List>,
    /// Test IDs to run. Empty means every test in the lists.
    pub filter: Vec<String>,
    pub timeout: Duration,
    pub credentials: Credentials,
    /// Bound where the test instance sends its model calls, one for each address of that host,
    /// and served during the run. A test that calls a model is not run if there is none.
    pub model_stand_in: Vec<TcpListener>,
    /// None logs nothing.
    pub log: Option<LogSink>,
}

/// Why no test was run at all.
#[derive(Debug, PartialEq, Eq)]
pub enum RunError {
    NoTests,
    /// Does not say which value: it can be a token typed in the wrong place.
    UnknownTest,
    CleartextCredentials,
    Client(String),
    StandIn(String),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::NoTests => {
                f.write_str("there are no tests in the selected lists, so nothing was checked")
            }
            RunError::UnknownTest => {
                f.write_str("a --filter value is not the ID of a test in the selected lists")
            }
            RunError::CleartextCredentials => f.write_str(
                "credentials are not sent over plain http except to this machine; use https",
            ),
            RunError::Client(reason) | RunError::StandIn(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for RunError {}

/// Runs one test, or gives `None` if it panics. The panic's payload is dropped unread.
async fn unwound<'a>(body: TestFn, context: &'a Context<'a>) -> Option<Result<(), Stop>> {
    let mut future = catch_unwind(AssertUnwindSafe(|| body(context))).ok()?;
    poll_fn(
        |cx| match catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(cx))) {
            Ok(poll) => poll.map(Some),
            Err(_) => Poll::Ready(None),
        },
    )
    .await
}

struct Verdict {
    outcome: Outcome,
    reason: Option<String>,
    request: Option<RequestLine>,
    gap: Option<Gap>,
}

impl Verdict {
    fn not_run(gap: Gap, reason: String) -> Self {
        Verdict {
            outcome: Outcome::NotRun,
            reason: Some(reason),
            request: None,
            gap: Some(gap),
        }
    }

    fn unwritten() -> Self {
        Verdict {
            outcome: Outcome::Unwritten,
            reason: Some("the suite does not have this test yet".to_owned()),
            request: None,
            gap: None,
        }
    }

    fn stopped(stop: Stop) -> Self {
        Verdict {
            outcome: match stop.kind {
                StopKind::Failed => Outcome::Failed,
                StopKind::Errored => Outcome::Errored,
                StopKind::NotBuilt => Outcome::NotBuilt,
                StopKind::CannotRun => return Verdict::not_run(Gap::NotDrivable, stop.reason),
            },
            reason: Some(stop.reason),
            request: stop.request,
            gap: None,
        }
    }
}

/// The verdict on a test that has run. What it met decides, whatever it returned: failed first,
/// then not built, then errored, and only then that it cannot run. conformance.md: a gateway that answers `no_executor` does not
/// conform.
fn judge(result: Option<Result<(), Stop>>, record: &Record) -> Verdict {
    let result = result.unwrap_or_else(|| {
        Err(Stop::errored(
            "the test panicked; this is a bug in the runner",
        ))
    });
    let (cannot_run, returned): (Option<Stop>, Option<Stop>) = match result.err() {
        Some(stop) if stop.kind == StopKind::CannotRun => (Some(stop), None),
        stop => (None, stop.filter(|stop| stop.kind != StopKind::NotBuilt)),
    };
    let met = [
        returned,
        record.failed.get().cloned(),
        record.errored.get().cloned(),
    ];
    let mut met: Vec<Stop> = met.into_iter().flatten().collect();
    if let Some(at) = met.iter().position(|stop| stop.kind == StopKind::Failed) {
        return Verdict::stopped(met.swap_remove(at));
    }
    if let Some(request) = record.not_built.get() {
        return Verdict::stopped(Stop::not_built().at(request));
    }
    match met.into_iter().next().or(cannot_run) {
        Some(stop) => Verdict::stopped(stop),
        None => Verdict {
            outcome: Outcome::Passed,
            reason: record.note.get().map(|note| (*note).to_owned()),
            request: None,
            gap: None,
        },
    }
}

/// What the tests of one run share.
struct Run<'a> {
    agents: HttpClient,
    people: HttpClient,
    config: &'a Config,
    redactor: Redactor,
    setup: RefCell<Option<Result<Fixture, Stop>>>,
    issued: RefCell<Vec<Secret>>,
    written: RefCell<Vec<String>>,
    stand_in: Option<StandIn>,
}

impl Run<'_> {
    fn context(&self, id: &'static str, effect: Effect, needs: &'static [Role]) -> Context<'_> {
        Context {
            id,
            effect,
            needs,
            agents: &self.agents,
            people: &self.people,
            credentials: &self.config.credentials,
            redactor: &self.redactor,
            log: self.config.log.as_deref(),
            record: Record::default(),
            setup: &self.setup,
            issued: &self.issued,
            written: &self.written,
            stand_in: self.stand_in.as_ref(),
        }
    }

    async fn guard(&self) -> Result<(), String> {
        let context = self.context("test-instance", Effect::ReadOnly, &[]);
        let one_url = self.config.agents == self.config.people;
        guard::check(&context, one_url).await
    }

    async fn execute(&self, test: &Test, body: TestFn) -> Verdict {
        let context = self.context(test.id, test.effect, test.needs);
        let result = unwound(body, &context).await;
        judge(result, &context.record)
    }

    /// `guard` holds the answer once a writing test has asked for it.
    async fn verdict(&self, test: &Test, guard: &mut Option<Result<(), String>>) -> Verdict {
        let body = match test.status {
            Status::NotDrivable(why) => {
                return Verdict::not_run(Gap::NotDrivable, why.to_owned());
            }
            Status::Implemented(body) => body,
            Status::TwoUrls(_) if self.config.agents.same_place(&self.config.people) => {
                return Verdict::not_run(Gap::NotDrivable, ONE_URL.to_owned());
            }
            Status::TwoUrls(body) | Status::NeedsStandIn(body) => body,
            Status::Unwritten => return Verdict::unwritten(),
        };
        let missing: Vec<String> = test
            .needs
            .iter()
            .filter(|&&role| self.config.credentials.get(role).is_none())
            .map(|role| format!("`{}`", role.name()))
            .collect();
        if !missing.is_empty() {
            let reason = format!("no credential for {}", missing.join(" and "));
            return Verdict::not_run(Gap::MissingCredential, reason);
        }
        if matches!(test.status, Status::NeedsStandIn(_)) && self.stand_in.is_none() {
            return Verdict::not_run(Gap::MissingStandIn, NO_STAND_IN.to_owned());
        }
        if test.effect == Effect::Writes {
            if guard.is_none() {
                *guard = Some(self.guard().await);
            }
            if let Some(Err(why)) = guard {
                return Verdict::not_run(Gap::WritesRefused, why.clone());
            }
        }
        self.execute(test, body).await
    }
}

/// Runs the selected tests one at a time, by phase and then registry order: they share the
/// gateway's state. The report keeps registry order, but for those that go first.
///
/// A test that panics is reported as errored. The caller's panic hook still sees the message,
/// unredacted, so a program that prints reports installs one that does not print it.
pub async fn run(registry: &Registry, config: &Config) -> Result<Report, RunError> {
    let exposed = config.agents.exposes_tokens() || config.people.exposes_tokens();
    if exposed && !config.credentials.is_empty() {
        return Err(RunError::CleartextCredentials);
    }
    let in_lists: Vec<&Test> = registry
        .tests()
        .iter()
        .filter(|test| config.lists.contains(&test.list))
        .collect();
    let known = |id: &String| in_lists.iter().any(|test| test.id == id.as_str());
    if !config.filter.iter().all(known) {
        return Err(RunError::UnknownTest);
    }
    let mut selected: Vec<(usize, &Test)> = in_lists
        .into_iter()
        .filter(|test| config.filter.is_empty() || config.filter.iter().any(|id| id == test.id))
        .enumerate()
        .collect();
    if selected.is_empty() {
        return Err(RunError::NoTests);
    }
    selected.sort_by_key(|(_, test)| test.phase);

    let client =
        |base: &BaseUrl| HttpClient::new(base.clone(), config.timeout).map_err(RunError::Client);
    let calls_a_model = selected
        .iter()
        .any(|(_, test)| matches!(test.status, Status::NeedsStandIn(_)));
    let serves = calls_a_model && !config.model_stand_in.is_empty();
    let stand_in = serves
        .then(|| StandIn::start(&config.model_stand_in))
        .transpose()
        .map_err(|e| {
            RunError::StandIn(format!("could not serve the model stand-in: {}", e.kind()))
        })?;
    let shared = Run {
        agents: client(&config.agents)?,
        people: client(&config.people)?,
        config,
        redactor: Redactor::default(),
        setup: RefCell::default(),
        issued: RefCell::default(),
        written: RefCell::default(),
        stand_in,
    };
    for secret in config.credentials.secrets() {
        shared.redactor.add(secret.expose());
    }

    let mut guard = None;
    let mut results = Vec::with_capacity(selected.len());
    for (at, test) in selected {
        let verdict = shared.verdict(test, &mut guard).await;
        let clean = |text: &str| shared.redactor.clean(text, REASON_CHARS);
        let place = (test.phase != Phase::Untouched, at);
        let result = TestResult {
            id: test.id,
            list: test.list,
            title: test.title,
            basis: test.basis,
            outcome: verdict.outcome,
            reason: verdict.reason.map(|r| clean(&r)),
            request: verdict.request.map(|mut r| {
                r.path = clean(&r.path);
                r
            }),
            gap: verdict.gap,
        };
        results.push((place, result));
    }
    results.sort_by_key(|(place, _)| *place);
    let results = results.into_iter().map(|(_, result)| result).collect();
    Ok(Report::new(
        config.lists.clone(),
        config.filter.clone(),
        results,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_that_cannot_run_hides_nothing_it_met() {
        let judged = |record: Record| judge(Some(Err(Stop::cannot_run("no room"))), &record);
        let met = |stop: Stop| {
            let record = Record::default();
            record.note(stop);
            judged(record).outcome
        };
        assert_eq!(met(Stop::errored("x")), Outcome::Errored);
        assert_eq!(met(Stop::failed("x")), Outcome::Failed);

        let record = Record::default();
        let request = RequestLine {
            method: "POST".to_owned(),
            path: "/v0/steward/lease/check-in".to_owned(),
        };
        record.not_built.set(request).unwrap();
        assert_eq!(judged(record).outcome, Outcome::NotBuilt);

        let alone = judged(Record::default());
        assert_eq!(alone.outcome, Outcome::NotRun);
        assert!(matches!(alone.gap, Some(Gap::NotDrivable)));
    }
}
