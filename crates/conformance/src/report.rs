//! The report. A change to the JSON shape that a reader could notice raises `SCHEMA_VERSION`.
//!
//! ```json
//! {
//!   "schemaVersion": 5,
//!   "runner": {"name": "geekofio-conformance", "version": "0.1.0"},
//!   "lists": ["core", "interface"],
//!   "filter": [],
//!   "run": {"startedAtUnixSeconds": 0, "durationMillis": 0},
//!   "tests": [{
//!     "id": "", "list": "core", "title": "", "basis": "",
//!     "outcome": "passed | failed | errored | notBuilt | notRun | unwritten",
//!     "reason": null,
//!     "request": {"method": "GET", "path": "/"}
//!   }],
//!   "summary": {"core": {"passed": 0, "failed": 0, "errored": 0, "notBuilt": 0, "notRun": 0,
//!                        "unwritten": 0}},
//!   "nothingChecked": ["core"],
//!   "conforms": false,
//!   "notDrivable": 0,
//!   "incomplete": {"writesRefused": 0, "missingCredential": 0, "missingStandIn": 0,
//!                  "notBuilt": 0, "unwritten": 0}
//! }
//! ```
//!
//! `run` is there only with --run-time. `reason` and `request` are null when there is none. The
//! `reason` of a passed test is a note on what it did not find.
//! `nothingChecked` names each selected list in which no test passed or failed. `notDrivable`
//! counts the selected tests the suite cannot drive yet: they were not checked, and are not held
//! against the gateway. `conforms` is true only if the core and interface lists were run whole
//! and every test in them that the suite can drive passed. `incomplete` counts the selected tests that got no verdict in this run,
//! by why; all zeros if none.
//!
//! Version 2 adds the `interface` list, the `notBuilt` outcome and count, `notDrivable` and
//! `incomplete`. Version 3 adds the `unwritten` outcome and counts, for tests the suite does not
//! have. `notBuilt` is only ever the gateway's. Version 4 adds `conforms`. Version 5 adds `missingStandIn`.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use crate::model::{List, RequestLine};

pub const SCHEMA_VERSION: u32 = 5;
/// conformance.md numbers its reference tests R1 to R47.
const REFERENCE_TESTS: usize = 47;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Passed,
    Failed,
    Errored,
    /// The gateway has not built what the test needs, so it is not judged.
    NotBuilt,
    NotRun,
    /// The suite does not have the test yet, so it judges nothing.
    Unwritten,
}

#[derive(Debug, Serialize)]
pub struct TestResult {
    pub id: &'static str,
    pub list: List,
    pub title: &'static str,
    pub basis: &'static str,
    pub outcome: Outcome,
    pub reason: Option<String>,
    pub request: Option<RequestLine>,
    #[serde(skip)]
    pub(crate) gap: Option<Gap>,
}

/// Why a test was not run.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Gap {
    WritesRefused,
    MissingCredential,
    MissingStandIn,
    /// From the registry alone: nothing a gateway answers may excuse a test.
    NotDrivable,
}

/// The selected tests that got no verdict in this run and count against it: those not run for
/// want of a write or a credential, those the gateway has not built and those the suite has not
/// written. Tests that cannot be driven yet are not among them.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Incomplete {
    pub writes_refused: usize,
    pub missing_credential: usize,
    pub missing_stand_in: usize,
    pub not_built: usize,
    pub unwritten: usize,
}

impl Incomplete {
    pub fn total(&self) -> usize {
        let skipped = self.writes_refused + self.missing_credential + self.missing_stand_in;
        skipped + self.not_built + self.unwritten
    }

    /// Each count that is not zero, in words.
    fn reasons(&self) -> String {
        let parts = [
            (self.writes_refused, "may not write to this gateway"),
            (self.missing_credential, "without a credential"),
            (self.missing_stand_in, "without a model stand-in"),
            (self.not_built, "not built by the gateway"),
            (self.unwritten, "not written by the suite"),
        ];
        let named: Vec<String> = parts
            .iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, why)| format!("{count} {why}"))
            .collect();
        named.join(", ")
    }
}

/// The lists every gateway must pass.
const REQUIRED: [List; 2] = [List::Core, List::Interface];

fn required(test: &TestResult) -> bool {
    REQUIRED.contains(&test.list)
}

fn undriven(test: &TestResult) -> bool {
    matches!(test.gap, Some(Gap::NotDrivable))
}

/// conformance.md: every test in the core and interface lists that the suite can run passes,
/// with none failed and none left unjudged.
fn conforms(
    lists: &[List],
    filter: &[String],
    tests: &[TestResult],
    nothing_checked: &[List],
) -> bool {
    let whole = REQUIRED
        .iter()
        .all(|list| lists.contains(list) && !nothing_checked.contains(list));
    whole
        && filter.is_empty()
        && tests
            .iter()
            .filter(|test| required(test) && !undriven(test))
            .all(|test| test.outcome == Outcome::Passed)
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub passed: usize,
    pub failed: usize,
    pub errored: usize,
    pub not_built: usize,
    pub not_run: usize,
    pub unwritten: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunTime {
    pub started_at_unix_seconds: u64,
    pub duration_millis: u64,
}

#[derive(Debug, Serialize)]
pub struct Runner {
    name: &'static str,
    version: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    schema_version: u32,
    runner: Runner,
    pub lists: Vec<List>,
    pub filter: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunTime>,
    pub tests: Vec<TestResult>,
    pub summary: BTreeMap<List, Counts>,
    pub nothing_checked: Vec<List>,
    pub conforms: bool,
    pub not_drivable: usize,
    pub incomplete: Incomplete,
}

impl Report {
    pub(crate) fn new(lists: Vec<List>, filter: Vec<String>, tests: Vec<TestResult>) -> Self {
        let mut summary: BTreeMap<List, Counts> =
            lists.iter().map(|l| (*l, Counts::default())).collect();
        let mut incomplete = Incomplete::default();
        let mut not_drivable = 0;
        for test in &tests {
            match test.gap {
                Some(Gap::WritesRefused) => incomplete.writes_refused += 1,
                Some(Gap::MissingCredential) => incomplete.missing_credential += 1,
                Some(Gap::MissingStandIn) => incomplete.missing_stand_in += 1,
                Some(Gap::NotDrivable) => not_drivable += 1,
                None => {}
            }
            incomplete.not_built += usize::from(test.outcome == Outcome::NotBuilt);
            incomplete.unwritten += usize::from(test.outcome == Outcome::Unwritten);
            let counts = summary.entry(test.list).or_default();
            match test.outcome {
                Outcome::Passed => counts.passed += 1,
                Outcome::Failed => counts.failed += 1,
                Outcome::Errored => counts.errored += 1,
                Outcome::NotBuilt => counts.not_built += 1,
                Outcome::NotRun => counts.not_run += 1,
                Outcome::Unwritten => counts.unwritten += 1,
            }
        }
        let nothing_checked: Vec<List> = summary
            .iter()
            .filter(|(_, c)| c.passed + c.failed == 0)
            .map(|(list, _)| *list)
            .collect();
        let conforms = conforms(&lists, &filter, &tests, &nothing_checked);
        Report {
            schema_version: SCHEMA_VERSION,
            runner: Runner {
                name: env!("CARGO_PKG_NAME"),
                version: env!("CARGO_PKG_VERSION"),
            },
            lists,
            filter,
            run: None,
            tests,
            summary,
            nothing_checked,
            conforms,
            not_drivable,
            incomplete,
        }
    }

    /// 0 only if every selected test the suite can drive ran and passed, and something was
    /// checked in every selected list. 1 if a test failed, else 2.
    pub fn exit_code(&self) -> u8 {
        let unjudged = self.incomplete.total() > 0 || self.summary.values().any(|c| c.errored > 0);
        if self.summary.values().any(|c| c.failed > 0) {
            1
        } else if unjudged || !self.nothing_checked.is_empty() {
            2
        } else {
            0
        }
    }

    /// How many core tests cannot be driven, if the whole list was selected, every other one
    /// passed and there is such a test.
    fn undriven_after_passing_core(&self) -> Option<usize> {
        if !self.filter.is_empty() {
            return None;
        }
        let core = || self.tests.iter().filter(|test| test.list == List::Core);
        let count = core().filter(|test| undriven(test)).count();
        let mut driven = core().filter(|test| !undriven(test)).peekable();
        let passed = driven.peek().is_some() && driven.all(|test| test.outcome == Outcome::Passed);
        (count > 0 && passed).then_some(count)
    }

    /// Why the run does not say that the gateway conforms. Nothing for a run of neither list.
    fn unconformity(&self) -> String {
        if !self.lists.iter().any(|list| REQUIRED.contains(list)) {
            return String::new();
        }
        let blocks = |test: &&TestResult| {
            required(test) && !undriven(test) && test.outcome != Outcome::Passed
        };
        let blocking: Vec<&TestResult> = self.tests.iter().filter(blocks).collect();
        let count = blocking.len();
        let tests = if count == 1 { "test" } else { "tests" };
        // conformance.md: a gateway that answers `no_executor` does not conform.
        let judged_against =
            |test: &&TestResult| matches!(test.outcome, Outcome::Failed | Outcome::NotBuilt);
        if blocking.iter().any(judged_against) {
            let blocks = if count == 1 { "blocks" } else { "block" };
            format!("the gateway does not conform: {count} {tests} {blocks} it\n")
        } else if count > 0 {
            format!(
                "this run cannot say whether the gateway conforms: {count} {tests} got no \
                 verdict\n"
            )
        } else {
            "this run cannot say whether the gateway conforms: it did not run the core and \
             interface lists whole\n"
                .to_owned()
        }
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self).map(|json| json + "\n")
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        // Writing to a String cannot fail.
        for test in &self.tests {
            let label = match test.outcome {
                Outcome::Passed => "passed",
                Outcome::Failed => "FAILED",
                Outcome::Errored => "ERRORED",
                Outcome::NotBuilt => "not built",
                Outcome::NotRun => "not run",
                Outcome::Unwritten => "unwritten",
            };
            let _ = write!(out, "{label:<9} {}  {}", test.id, test.title);
            if let Some(reason) = &test.reason {
                let _ = write!(out, ": {reason}");
            }
            if let Some(request) = &test.request {
                let _ = write!(out, " ({} {})", request.method, request.path);
            }
            out.push('\n');
            if test.list != List::Selftest {
                let _ = writeln!(out, "{:13}\"{}\"", "", test.basis);
            }
        }
        out.push('\n');
        for (list, c) in &self.summary {
            let _ = write!(
                out,
                "{}: {} passed, {} failed, {} errored, {} not built, {} not run",
                list.name(),
                c.passed,
                c.failed,
                c.errored,
                c.not_built,
                c.not_run
            );
            if c.unwritten > 0 {
                let _ = write!(out, ", {} not written by the suite", c.unwritten);
            }
            out.push('\n');
        }
        if !self.nothing_checked.is_empty() {
            let names: Vec<&str> = self.nothing_checked.iter().map(|l| l.name()).collect();
            let _ = writeln!(out, "nothing was checked in: {}", names.join(", "));
        }
        if self.lists.contains(&List::Reference) && self.filter.is_empty() {
            let reference = self.tests.iter().filter(|t| t.list == List::Reference);
            let had = reference.count();
            if had < REFERENCE_TESTS {
                let _ = writeln!(
                    out,
                    "the suite has {had} of the {REFERENCE_TESTS} tests of the reference list"
                );
            }
        }
        if self.not_drivable > 0 {
            let _ = writeln!(
                out,
                "not checked: {} of {} tests cannot be driven",
                self.not_drivable,
                self.tests.len()
            );
        }
        if self.conforms {
            let undriven = self
                .tests
                .iter()
                .filter(|test| required(test) && undriven(test));
            let _ = match undriven.count() {
                0 => writeln!(
                    out,
                    "the gateway conforms: every core and interface test passed"
                ),
                count => writeln!(
                    out,
                    "the gateway conforms: every core and interface test the suite can drive \
                     passed; {count} cannot be driven, so they are not checked"
                ),
            };
        } else {
            if let Some(undriven) = self.undriven_after_passing_core() {
                let _ = writeln!(
                    out,
                    "the gateway passed every core test the suite can drive; {undriven} core \
                     tests cannot be driven yet, so they are not checked"
                );
            }
        }
        if self.incomplete.total() > 0 {
            let _ = writeln!(
                out,
                "incomplete: {} of {} tests were skipped or not built: {}",
                self.incomplete.total(),
                self.tests.len(),
                self.incomplete.reasons()
            );
        }
        if !self.conforms {
            out.push_str(&self.unconformity());
        }
        if self.lists.contains(&List::Selftest) {
            out.push_str("The self-test says nothing about whether a gateway conforms.\n");
        }
        if let Some(run) = &self.run {
            let _ = writeln!(
                out,
                "started at {} (Unix seconds), took {} ms",
                run.started_at_unix_seconds, run.duration_millis
            );
        }
        out
    }
}
