use std::fmt;
use std::time::Duration;

use crate::client::{BaseUrl, HttpClient};
use crate::context::Context;
use crate::model::{List, Registry, Status, StopKind, Test};
use crate::redact::{Credentials, Redactor};
use crate::report::{Outcome, Report, TestResult};

const REASON_CHARS: usize = 500;

pub struct Config {
    pub base: BaseUrl,
    pub lists: Vec<List>,
    /// Test IDs to run. Empty means every test in the lists.
    pub filter: Vec<String>,
    pub timeout: Duration,
    pub credentials: Credentials,
    pub verbose: bool,
}

/// Why no test was run at all.
#[derive(Debug, PartialEq, Eq)]
pub enum RunError {
    NoTests,
    UnknownTest(String),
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
            RunError::UnknownTest(id) => {
                write!(f, "no test in the selected list has the ID `{id}`")
            }
            RunError::CleartextCredentials => f.write_str(
                "credentials are not sent over plain http except to this machine; use https",
            ),
            RunError::Client(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for RunError {}

/// Runs the selected tests one at a time, in registry order: they share the gateway's state.
pub async fn run(registry: &Registry, config: &Config) -> Result<Report, RunError> {
    if config.base.exposes_tokens() && !config.credentials.is_empty() {
        return Err(RunError::CleartextCredentials);
    }
    let in_lists: Vec<&Test> = registry
        .tests()
        .iter()
        .filter(|test| config.lists.contains(&test.list))
        .collect();
    if let Some(unknown) = config
        .filter
        .iter()
        .find(|id| !in_lists.iter().any(|test| test.id == id.as_str()))
    {
        return Err(RunError::UnknownTest(unknown.clone()));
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
                    verbose: config.verbose,
                };
                match body(&context).await {
                    Ok(()) => (Outcome::Passed, None, None),
                    Err(stop) => {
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
