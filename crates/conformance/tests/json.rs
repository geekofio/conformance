//! The JSON report as the built program prints it.

mod common;

use std::process::{Command, Output};

use common::StandIn;
use serde_json::{Value, json};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_geekofio-conformance"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn json_has_its_documented_shape_and_repeats_byte_for_byte() {
    let server = StandIn::start();
    let args = [server.url.as_str(), "--selftest", "--format", "json"];
    let first = run(&args);
    let second = run(&args);
    assert_eq!(first.status.code(), Some(1));
    assert_eq!(first.stdout, second.stdout);

    let basis = "none: this checks the runner, not the charter";
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(
        report,
        json!({
            "schemaVersion": 5,
            "runner": {"name": "geekofio-conformance", "version": env!("CARGO_PKG_VERSION")},
            "lists": ["selftest"],
            "filter": [],
            "tests": [
                {
                    "id": "selftest-pass", "list": "selftest",
                    "title": "The stand-in answers ok", "basis": basis,
                    "outcome": "passed", "reason": null, "request": null
                },
                {
                    "id": "selftest-fail", "list": "selftest",
                    "title": "The stand-in refuses, and the test expects ok", "basis": basis,
                    "outcome": "failed", "reason": "expected status 200, got 403",
                    "request": {"method": "GET", "path": "/selftest/refused"}
                },
                {
                    "id": "selftest-panic", "list": "selftest",
                    "title": "A test that panics is reported and the run goes on", "basis": basis,
                    "outcome": "errored",
                    "reason": "the test panicked; this is a bug in the runner", "request": null
                },
                {
                    "id": "selftest-people", "list": "selftest",
                    "title": "The people's base URL answers ok", "basis": basis,
                    "outcome": "passed", "reason": null, "request": null
                },
                {
                    "id": "selftest-write", "list": "selftest",
                    "title": "A write reaches a test instance", "basis": basis,
                    "outcome": "passed", "reason": null, "request": null
                },
                {
                    "id": "selftest-not-built", "list": "selftest",
                    "title": "An action that is not built is not judged", "basis": basis,
                    "outcome": "notBuilt",
                    "reason": "the gateway answered `no_executor`: it has not built this",
                    "request": {"method": "POST", "path": "/selftest/not-built"}
                },
                {
                    "id": "selftest-fail-not-built", "list": "selftest",
                    "title": "A failure stands when a later action is not built", "basis": basis,
                    "outcome": "failed", "reason": "expected status 200, got 403",
                    "request": {"method": "GET", "path": "/selftest/refused"}
                },
                {
                    "id": "selftest-settle", "list": "selftest",
                    "title": "A call that ends later is waited for", "basis": basis,
                    "outcome": "passed", "reason": null, "request": null
                },
                {
                    "id": "selftest-dropped-failure", "list": "selftest",
                    "title": "A failure the test drops still fails it", "basis": basis,
                    "outcome": "failed", "reason": "expected status 200, got 403",
                    "request": {"method": "GET", "path": "/selftest/refused"}
                },
                {
                    "id": "selftest-dropped-error", "list": "selftest",
                    "title": "An error the test drops still errors it", "basis": basis,
                    "outcome": "errored",
                    "reason": "the 200 response is not the JSON the test expects",
                    "request": {"method": "GET", "path": "/selftest/garbled"}
                }
            ],
            "summary": {"selftest": {
                "passed": 4, "failed": 3, "errored": 2, "notBuilt": 1, "notRun": 0, "unwritten": 0
            }},
            "nothingChecked": [],
            "conforms": false,
            "notDrivable": 0,
            "incomplete": {
                "writesRefused": 0, "missingCredential": 0, "missingStandIn": 0, "notBuilt": 1,
                "unwritten": 0
            }
        })
    );
}

#[test]
fn run_time_is_added_only_when_asked_for() {
    let server = StandIn::start();
    let args = [&server.url, "--selftest", "--format", "json", "--run-time"];
    let report: Value = serde_json::from_slice(&run(&args).stdout).unwrap();
    assert!(report["run"]["startedAtUnixSeconds"].as_u64().unwrap() > 1_700_000_000);
    assert!(report["run"]["durationMillis"].is_u64());
}
