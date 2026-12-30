//! Drives the built program against the stand-in.

mod common;

use std::net::TcpListener;
use std::process::{Command, Output};

use common::StandIn;
use serde_json::{Value, json};

const TOKEN: &str = "tok-selftest-7f3a9c1e55d04b2a";

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_geekofio-conformance"));
    command.args(args).env("SELFTEST_TOKEN", TOKEN);
    command
}

fn run(args: &[&str]) -> Output {
    command(args).output().unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// A port that was free a moment ago and has no listener.
fn closed_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

#[test]
fn all_pass_exits_0() {
    let server = StandIn::start();
    let output = run(&[&server.url, "--selftest", "--filter", "selftest-pass"]);
    assert_eq!(code(&output), 0, "{output:?}");
    let out = text(&output.stdout);
    assert!(out.contains("passed   selftest-pass"), "{out}");
    assert!(!out.contains("selftest-fail"), "{out}");
    assert!(
        out.contains("selftest: 1 passed, 0 failed, 0 errored, 0 not run"),
        "{out}"
    );
    let paths: Vec<String> = server.seen().into_iter().map(|s| s.path).collect();
    assert_eq!(paths, ["/selftest/ok"]);
}

#[test]
fn one_failure_exits_1_and_says_which_request() {
    let server = StandIn::start();
    let output = run(&[&server.url, "--selftest"]);
    assert_eq!(code(&output), 1, "{output:?}");
    let out = text(&output.stdout);
    assert!(out.contains("passed   selftest-pass"), "{out}");
    assert!(out.contains("FAILED   selftest-fail"), "{out}");
    assert!(
        out.contains("expected status 200, got 403 (GET /selftest/refused)"),
        "{out}"
    );
    assert!(out.contains("says nothing about whether a gateway conforms"));
}

#[test]
fn unreachable_exits_2_as_errored() {
    let output = run(&[&closed_url(), "--selftest", "--format", "json"]);
    assert_eq!(code(&output), 2, "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["summary"]["selftest"],
        json!({"passed": 0, "failed": 0, "errored": 2, "notRun": 0})
    );
    assert_eq!(
        report["tests"][0]["reason"],
        "could not connect to the gateway: connection refused"
    );
}

#[test]
fn a_base_path_is_kept() {
    let server = StandIn::start();
    let url = format!("{}/base/", server.url);
    let output = run(&[&url, "--selftest", "--filter", "selftest-pass"]);
    assert_eq!(code(&output), 0, "{output:?}");
    assert_eq!(server.seen()[0].path, "/base/selftest/ok");
}

#[test]
fn json_has_its_documented_shape_and_repeats_byte_for_byte() {
    let server = StandIn::start();
    let args = [server.url.as_str(), "--selftest", "--format", "json"];
    let first = run(&args);
    let second = run(&args);
    assert_eq!(code(&first), 1);
    assert_eq!(first.stdout, second.stdout);

    let basis = "none: this checks the runner, not the charter";
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(
        report,
        json!({
            "schemaVersion": 1,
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
                }
            ],
            "summary": {"selftest": {"passed": 1, "failed": 1, "errored": 0, "notRun": 0}}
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

#[test]
fn a_credential_is_sent_and_never_printed() {
    let server = StandIn::start();
    let unreachable = closed_url();
    let credential = "selftest=SELFTEST_TOKEN";
    for url in [server.url.as_str(), unreachable.as_str()] {
        for format in ["text", "json"] {
            let output = run(&[
                url,
                "--selftest",
                "--verbose",
                "--credential",
                credential,
                "--format",
                format,
            ]);
            let all = text(&output.stdout) + &text(&output.stderr);
            assert_ne!(code(&output), 0);
            assert!(!all.contains(TOKEN), "{all}");
            assert!(!all.contains(&TOKEN[..12]), "{all}");
            if url == server.url {
                // The stand-in echoed it, so this proves the redaction ran.
                assert!(all.contains(r#""echo":"Bearer [redacted]""#), "{all}");
            }
        }
    }
    let sent = format!("Bearer {TOKEN}");
    assert!(
        server
            .seen()
            .iter()
            .all(|s| s.authorization.as_deref() == Some(sent.as_str()))
    );
}

#[test]
fn requests_name_only_the_program_and_version() {
    let server = StandIn::start();
    run(&[&server.url, "--selftest"]);
    let agent = concat!("geekofio-conformance/", env!("CARGO_PKG_VERSION"));
    let seen = server.seen();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|s| s.user_agent.as_deref() == Some(agent)));
    assert!(seen.iter().all(|s| s.authorization.is_none()));
}

#[test]
fn usage_errors_exit_2_without_contacting_anything() {
    let server = StandIn::start();
    let url = server.url.as_str();
    let cases: &[(&[&str], &str)] = &[
        (&[url], "nothing was checked"),
        (&[url, "--list", "both"], "nothing was checked"),
        (
            &[url, "--selftest", "--filter", "nope"],
            "has the ID `nope`",
        ),
        (
            &[url, "--selftest", "--list", "core"],
            "cannot be used with",
        ),
        (&[url, "--selftest", "--timeout", "0"], "--timeout"),
        (&["gateway.invalid", "--selftest"], "base URL"),
        (&[url, "--credential", TOKEN], "NAME=VARIABLE"),
        (&[url, "--credential", "a=NOT_SET_ANYWHERE"], "not set"),
        (
            &[
                "http://gateway.invalid",
                "--selftest",
                "--credential",
                "selftest=SELFTEST_TOKEN",
            ],
            "use https",
        ),
    ];
    for (args, expected) in cases {
        let output = run(args);
        let err = text(&output.stderr);
        assert_eq!(code(&output), 2, "{args:?} {err}");
        assert!(err.contains(expected), "{args:?} {err}");
        assert!(!err.contains(TOKEN), "{err}");
        assert!(output.stdout.is_empty());
    }
    assert!(server.seen().is_empty());
}

#[test]
fn help_names_every_flag_and_the_exit_status() {
    let output = run(&["--help"]);
    assert_eq!(code(&output), 0);
    let help = text(&output.stdout);
    for part in [
        "<BASE_URL>",
        "--credential <NAME=VARIABLE>",
        "--list",
        "--selftest",
        "--filter <ID>",
        "--format",
        "--timeout <SECONDS>",
        "--run-time",
        "--verbose",
        "Exit status",
    ] {
        assert!(help.contains(part), "{part} missing from {help}");
    }
}
