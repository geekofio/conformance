use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::pin::Pin;

use serde::Serialize;

use crate::context::Context;
use crate::credentials::Role;

pub type TestFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Stop>> + 'a>>;
pub type TestFn = for<'a> fn(&'a Context<'a>) -> TestFuture<'a>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum List {
    Core,
    Interface,
    Reference,
    /// Proves the runner against a stand-in server and says nothing about a gateway.
    Selftest,
}

impl List {
    pub fn name(self) -> &'static str {
        match self {
            List::Core => "core",
            List::Interface => "interface",
            List::Reference => "reference",
            List::Selftest => "selftest",
        }
    }
}

/// What a test may do to the gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Sends only GET and HEAD. Anything else is refused before it leaves.
    ReadOnly,
    /// Runs only against a gateway that says it is a test instance.
    Writes,
}

/// When in a run a test goes. Phases run in this order, and registry order holds within one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// Needs the gateway as it was started, before any test has changed it.
    Untouched,
    Normal,
    /// Changes what other tests rely on, so it follows them.
    Last,
    /// Spends the most under the cap, so it follows those too.
    Final,
}

pub enum Status {
    Implemented(TestFn),
    NotDrivable(&'static str),
    /// Cannot be driven unless the agents' base URL and the people's differ.
    TwoUrls(TestFn),
    /// Cannot be driven without an address for the model stand-in.
    NeedsStandIn(TestFn),
    /// The suite has no code for it. It is reported as unwritten, and the run is incomplete.
    Unwritten,
}

pub struct Test {
    pub id: &'static str,
    pub list: List,
    pub title: &'static str,
    /// The charter sentence or section the test rests on.
    pub basis: &'static str,
    pub effect: Effect,
    pub phase: Phase,
    /// The credentials the test uses. It is not run unless all are given.
    pub needs: &'static [Role],
    pub status: Status,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegistryError {
    DuplicateId(&'static str),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::DuplicateId(id) => write!(f, "two tests have the ID `{id}`"),
        }
    }
}

impl std::error::Error for RegistryError {}

pub struct Registry {
    tests: Vec<Test>,
}

impl Registry {
    pub fn new(tests: Vec<Test>) -> Result<Self, RegistryError> {
        let mut seen = HashSet::new();
        if let Some(test) = tests.iter().find(|test| !seen.insert(test.id)) {
            return Err(RegistryError::DuplicateId(test.id));
        }
        Ok(Registry { tests })
    }

    /// Every test the program ships.
    pub fn standard() -> Result<Self, RegistryError> {
        let mut tests = crate::cases::tests();
        tests.extend(crate::selftest::tests());
        Registry::new(tests)
    }

    pub fn tests(&self) -> &[Test] {
        &self.tests
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestLine {
    pub method: String,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopKind {
    Failed,
    Errored,
    NotBuilt,
    /// The charter says the test cannot run here and is not counted.
    CannotRun,
}

/// Why a test did not pass. A test gets one from its context or an answer, which record it.
#[derive(Debug, Clone)]
pub struct Stop {
    pub(crate) kind: StopKind,
    pub(crate) reason: String,
    pub(crate) request: Option<RequestLine>,
}

impl Stop {
    fn new(kind: StopKind, reason: impl Into<String>) -> Self {
        Stop {
            kind,
            reason: reason.into(),
            request: None,
        }
    }

    pub(crate) fn failed(reason: impl Into<String>) -> Self {
        Stop::new(StopKind::Failed, reason)
    }

    pub(crate) fn errored(reason: impl Into<String>) -> Self {
        Stop::new(StopKind::Errored, reason)
    }

    /// The gateway says it has not built what was asked for, so there is nothing to judge.
    pub(crate) fn not_built() -> Self {
        Stop::new(
            StopKind::NotBuilt,
            "the gateway answered `no_executor`: it has not built this",
        )
    }

    /// Only where conformance.md says so: what a gateway answers excuses no other test.
    pub(crate) fn cannot_run(reason: impl Into<String>) -> Self {
        Stop::new(StopKind::CannotRun, reason)
    }

    pub(crate) fn at(mut self, request: &RequestLine) -> Self {
        self.request = Some(request.clone());
        self
    }
}
