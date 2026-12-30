//! The report. A change to the JSON shape that a reader could notice raises `SCHEMA_VERSION`.
//!
//! ```json
//! {
//!   "schemaVersion": 2,
//!   "runner": {"name": "geekofio-conformance", "version": "0.1.0"},
//!   "lists": ["core", "interface"],
//!   "filter": [],
//!   "run": {"startedAtUnixSeconds": 0, "durationMillis": 0},
//!   "tests": [{
//!     "id": "", "list": "core", "title": "", "basis": "",
//!     "outcome": "passed | failed | errored | notBuilt | notRun",
//!     "reason": null,
//!     "request": {"method": "GET", "path": "/"}
//!   }],
//!   "summary": {"core": {"passed": 0, "failed": 0, "errored": 0, "notBuilt": 0, "notRun": 0}},
//!   "nothingChecked": ["core"]
//! }
//! ```
//!
//! `run` is there only with --run-time. `reason` and `request` are null when there is none.
//! `nothingChecked` names each selected list in which no test passed or failed.
//!
//! Version 2 adds the `interface` list, the `notBuilt` outcome and the `notBuilt` count.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use crate::model::{List, RequestLine};

pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Passed,
    Failed,
    Errored,
    /// The gateway has not built what the test needs, so it is not judged.
    NotBuilt,
    NotRun,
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
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub passed: usize,
    pub failed: usize,
    pub errored: usize,
    pub not_built: usize,
    pub not_run: usize,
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
}

impl Report {
    pub(crate) fn new(lists: Vec<List>, filter: Vec<String>, tests: Vec<TestResult>) -> Self {
        let mut summary: BTreeMap<List, Counts> =
            lists.iter().map(|l| (*l, Counts::default())).collect();
        for test in &tests {
            let counts = summary.entry(test.list).or_default();
            match test.outcome {
                Outcome::Passed => counts.passed += 1,
                Outcome::Failed => counts.failed += 1,
                Outcome::Errored => counts.errored += 1,
                Outcome::NotBuilt => counts.not_built += 1,
                Outcome::NotRun => counts.not_run += 1,
            }
        }
        let nothing_checked = summary
            .iter()
            .filter(|(_, c)| c.passed + c.failed == 0)
            .map(|(list, _)| *list)
            .collect();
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
        }
    }

    /// 1 if a test failed, else 2 if one could not be judged or a list had nothing checked,
    /// else 0. A test that is not built or not run is neither a failure nor checked.
    pub fn exit_code(&self) -> u8 {
        if self.summary.values().any(|c| c.failed > 0) {
            1
        } else if !self.nothing_checked.is_empty() || self.summary.values().any(|c| c.errored > 0) {
            2
        } else {
            0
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
            };
            let _ = write!(out, "{label:<9} {}  {}", test.id, test.title);
            if let Some(reason) = &test.reason {
                let _ = write!(out, ": {reason}");
            }
            if let Some(request) = &test.request {
                let _ = write!(out, " ({} {})", request.method, request.path);
            }
            out.push('\n');
        }
        out.push('\n');
        for (list, c) in &self.summary {
            let _ = writeln!(
                out,
                "{}: {} passed, {} failed, {} errored, {} not built, {} not run",
                list.name(),
                c.passed,
                c.failed,
                c.errored,
                c.not_built,
                c.not_run
            );
        }
        if !self.nothing_checked.is_empty() {
            let names: Vec<&str> = self.nothing_checked.iter().map(|l| l.name()).collect();
            let _ = writeln!(out, "nothing was checked in: {}", names.join(", "));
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
