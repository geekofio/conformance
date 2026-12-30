use std::fmt;
use std::future::poll_fn;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::task::Poll;
use std::time::Duration;

use crate::client::{BaseUrl, HttpClient};
use crate::context::Context;
use crate::credentials::Credentials;
use crate::model::{List, Registry, Status, Stop, StopKind, Test, TestFn};
use crate::redact::Redactor;
use crate::report::{Outcome, Report, TestResult};

const REASON_CHARS: usize = 500;

/// Takes one log line at a time, already redacted.
pub type LogSink = Box<dyn Fn(&str)>;

pub struct Config {
    pub base: BaseUrl,
    pub lists: Vec<List>,
    /// Test IDs to run. Empty means every test in the lists.
    pub filter: Vec<String>,
    pub timeout: Duration,
    pub credentials: Credentials,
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
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::NoTests => f.write_str(
                "there are no tests in the selected list, so nothing was checked; \
                 the suite has no conformance cases yet",
            ),
            RunError::UnknownTest => {
                f.write_str("a --filter value is not the ID of a test in the selected list")
            }
            RunError::CleartextCredentials => f.write_str(
                "credentials are not sent over plain http except to this machine; use https",
            ),
            RunError::Client(reason) => f.write_str(reason),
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

/// Runs the selected tests one at a time, in registry order: they share the gateway's state.
///
/// A test that panics is reported as errored. The caller's panic hook still sees the message,
/// unredacted, so a program that prints reports installs one that does not print it.
pub async fn run(registry: &Registry, config: &Config) -> Result<Report, RunError> {
    if config.base.exposes_tokens() && !config.credentials.is_empty() {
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
    let selected: Vec<&Test> = in_lists
        .into_iter()
        .filter(|test| config.filter.is_empty() || config.filter.iter().any(|id| id == test.id))
        .collect();
    if selected.is_empty() {
        return Err(RunError::NoTests);
    }

    let client = HttpClient::new(config.base.clone(), config.timeout).map_err(RunError::Client)?;
    let redactor = Redactor::default();
    for secret in config.credentials.secrets() {
        redactor.add(secret.expose());
    }

    let mut results = Vec::with_capacity(selected.len());
    for test in selected {
        let (outcome, reason, request) = match test.status {
            Status::NotDrivable(why) => (Outcome::NotRun, Some(why.to_owned()), None),
            Status::Implemented(body) => {
                let context = Context {
                    id: test.id,
                    client: &client,
                    credentials: &config.credentials,
                    redactor: &redactor,
                    log: config.log.as_deref(),
                };
                match unwound(body, &context).await {
                    None => (
                        Outcome::Errored,
                        Some("the test panicked; this is a bug in the runner".to_owned()),
                        None,
                    ),
                    Some(Ok(())) => (Outcome::Passed, None, None),
                    Some(Err(stop)) => {
                        let outcome = match stop.kind {
                            StopKind::Failed => Outcome::Failed,
                            StopKind::Errored => Outcome::Errored,
                        };
                        (outcome, Some(stop.reason), stop.request)
                    }
                }
            }
        };
        results.push(TestResult {
            id: test.id,
            list: test.list,
            title: test.title,
            basis: test.basis,
            outcome,
            reason: reason.map(|r| redactor.clean(&r, REASON_CHARS)),
            request: request.map(|mut r| {
                r.path = redactor.clean(&r.path, REASON_CHARS);
                r
            }),
        });
    }
    Ok(Report::new(
        config.lists.clone(),
        config.filter.clone(),
        results,
    ))
}
