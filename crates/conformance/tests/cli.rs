//! Drives the built program against the stand-in.

mod common;

use std::net::{TcpListener, ToSocketAddrs};
use std::process::{Command, Output};

use common::{StandIn, closed_url};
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

#[test]
fn all_pass_exits_0() {
    let server = StandIn::start();
    let output = run(&[&server.url, "--selftest", "--filter", "selftest-pass"]);
    assert_eq!(code(&output), 0, "{output:?}");
    let out = text(&output.stdout);
    assert!(out.contains("passed    selftest-pass"), "{out}");
    assert!(!out.contains("selftest-fail"), "{out}");
    assert!(
        out.contains("selftest: 1 passed, 0 failed, 0 errored, 0 not built, 0 not run"),
        "{out}"
    );
    assert_eq!(server.paths(), ["/selftest/ok"]);
}

#[test]
fn one_failure_exits_1_and_says_which_request() {
    let server = StandIn::start();
    let output = run(&[&server.url, "--selftest"]);
    assert_eq!(code(&output), 1, "{output:?}");
    let out = text(&output.stdout);
    assert!(out.contains("passed    selftest-pass"), "{out}");
    assert!(out.contains("FAILED    selftest-fail"), "{out}");
    assert!(out.contains("passed    selftest-people"), "{out}");
    assert!(out.contains("passed    selftest-write"), "{out}");
    assert!(out.contains("not built selftest-not-built"), "{out}");
    assert!(out.contains("passed    selftest-settle"), "{out}");
    assert!(out.contains("FAILED    selftest-fail-not-built"), "{out}");
    assert!(out.contains("FAILED    selftest-dropped-failure"), "{out}");
    assert!(out.contains("ERRORED   selftest-dropped-error"), "{out}");
    assert!(
        out.contains("incomplete: 1 of 10 tests were skipped or not built: 1 not built"),
        "{out}"
    );
    assert!(
        out.contains("expected status 200, got 403 (GET /selftest/refused)"),
        "{out}"
    );
    assert!(out.contains("says nothing about whether a gateway conforms"));
}

#[test]
fn a_panicking_test_is_reported_and_its_message_is_not_printed() {
    let server = StandIn::start();
    let output = run(&[&server.url, "--selftest", "--verbose"]);
    assert_eq!(code(&output), 1, "{output:?}");
    let out = text(&output.stdout);
    assert!(out.contains("ERRORED   selftest-panic"), "{out}");
    assert!(out.contains("the test panicked"), "{out}");
    let all = out + &text(&output.stderr);
    assert!(all.contains("a panic was caught"), "{all}");
    assert!(!all.contains("must not be printed"), "{all}");
    assert!(all.contains(r#"body: {"echo":"","ok":false}"#), "{all}");
}

#[test]
fn unreachable_exits_2_as_errored() {
    let output = run(&[&closed_url(), "--selftest", "--format", "json"]);
    assert_eq!(code(&output), 2, "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["summary"]["selftest"],
        json!({"passed": 0, "failed": 0, "errored": 6, "notBuilt": 0, "notRun": 4, "unwritten": 0})
    );
    assert_eq!(report["nothingChecked"], json!(["selftest"]));
    assert_eq!(
        report["tests"][0]["reason"],
        "could not connect to the gateway: connection refused"
    );
    assert_eq!(
        report["tests"][4]["reason"],
        "nothing is written: GET /v0/published failed: could not connect to the gateway: \
         connection refused"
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
fn a_run_that_could_not_judge_a_selected_test_exits_2() {
    let server = StandIn::start();
    let args = ["--selftest", "--filter", "selftest-pass", "--filter"];
    let output = command(&[&server.url])
        .args(args)
        .arg("selftest-not-built")
        .output()
        .unwrap();
    assert_eq!(code(&output), 2, "{output:?}");
}

#[test]
fn nothing_is_written_unless_both_base_urls_declare_a_test_instance() {
    let yes = StandIn::start();
    let no = StandIn::publishing(200, r#"{"testInstance":false}"#);
    for (agents, people) in [(&yes, &no), (&no, &yes)] {
        let output = run(&[
            &agents.url,
            "--people-url",
            &people.url,
            "--selftest",
            "--filter",
            "selftest-write",
        ]);
        assert_eq!(code(&output), 2, "{output:?}");
        let out = text(&output.stdout);
        assert!(out.contains("not run   selftest-write"), "{out}");
        assert!(out.contains("1 may not write to this gateway"), "{out}");
    }
    assert!(
        yes.seen()
            .iter()
            .chain(&no.seen())
            .all(|s| s.method == "GET")
    );
}

#[test]
fn a_value_typed_in_the_wrong_place_is_never_repeated() {
    let server = StandIn::start();
    let url = server.url.as_str();
    let equals = format!("--token={TOKEN}");
    let joined = format!("--selftest={TOKEN}");
    // The token is a well-formed credential name, so it gets past the syntax check.
    let unset = format!("{TOKEN}=NOT_SET_ANYWHERE");
    let as_variable = format!("steward={TOKEN}");
    let repeated = format!("{TOKEN}=SELFTEST_TOKEN");
    let userinfo = format!("https://{TOKEN}@gateway.invalid");
    let password = format!("https://user:{TOKEN}@gateway.invalid");
    let query = format!("https://gateway.invalid/?token={TOKEN}");
    let fragment = format!("https://gateway.invalid/#{TOKEN}");
    let port = format!("https://gateway.invalid:{TOKEN}");
    let scheme = format!("{TOKEN}://gateway.invalid");
    let steward_twice = "steward=SELFTEST_TOKEN";
    let cases: &[&[&str]] = &[
        &[
            url,
            "--credential",
            steward_twice,
            "--credential",
            steward_twice,
        ],
        &[url, "--people-url", &userinfo],
        &[url, "--people-url", &query],
        &[url, "--people-url", &fragment],
        &[url, "--people-url", &port],
        &[url, "--people-url", &scheme],
        &[url, "--people-url", TOKEN],
        &[url, "--credential", &unset],
        &[url, "--credential", &as_variable],
        &[url, "--credential", &repeated, "--credential", &repeated],
        &[&userinfo],
        &[&password],
        &[&query],
        &[&fragment],
        &[&port],
        &[&scheme],
        &[url, "--credential", "steward", TOKEN],
        &["--credential", "steward", TOKEN, url],
        &[url, &equals],
        &[url, &joined],
        &[url, TOKEN],
        &[TOKEN],
        &[url, "--filter", TOKEN],
        &[url, "--selftest", "--filter", TOKEN],
        &[url, "--list", TOKEN],
        &[url, "--format", TOKEN],
        &[url, "--timeout", TOKEN],
        &[url, "--verbose", "--credential", TOKEN],
    ];
    for args in cases {
        let output = run(args);
        let all = text(&output.stdout) + &text(&output.stderr);
        assert_eq!(code(&output), 2, "{args:?} {all}");
        assert!(all.starts_with("error: "), "{args:?} {all}");
        assert!(!all.contains(&TOKEN[..12]), "{args:?} {all}");
    }
    assert!(server.seen().is_empty());
}

#[test]
fn a_certificate_loading_error_does_not_quote_the_path() {
    let marker = "marker-7f3a9c1e";
    let output = command(&["https://127.0.0.1:1", "--selftest", "--verbose"])
        .env("SSL_CERT_FILE", format!("/nonexistent/{marker}.pem"))
        .env_remove("SSL_CERT_DIR")
        .output()
        .unwrap();
    let all = text(&output.stdout) + &text(&output.stderr);
    assert_eq!(code(&output), 2, "{all}");
    assert!(all.contains("could not load any root certificate"), "{all}");
    assert!(!all.contains(marker), "{all}");
}

#[test]
fn requests_name_only_the_program_and_version() {
    let server = StandIn::start();
    run(&[&server.url, "--selftest"]);
    let agent = concat!("geekofio-conformance/", env!("CARGO_PKG_VERSION"));
    let seen = server.seen();
    // 6 test reads, 1 guard read, 3 POSTs, then the settle POST and its 3 reads.
    assert_eq!(seen.len(), 14);
    assert!(seen.iter().all(|s| s.user_agent.as_deref() == Some(agent)));
    assert!(seen.iter().all(|s| s.authorization.is_none()));
}

#[test]
fn usage_errors_exit_2_without_contacting_anything() {
    let server = StandIn::start();
    let url = server.url.as_str();
    let cases: &[(&[&str], &str)] = &[
        (
            &[
                url,
                "--credential",
                "lease-holder=SELFTEST_TOKEN",
                "--credential",
                "role-holder=SELFTEST_TOKEN",
            ],
            "the `role-holder` and `lease-holder` credentials hold the same value",
        ),
        (
            &[url, "--model-stand-in", TOKEN],
            "--model-stand-in must be a host and a port",
        ),
        (
            &[url, "--selftest", "--model-stand-in", "127.0.0.1:0"],
            "cannot be used with",
        ),
        (&[url, "--list", "both"], "--list"),
        (
            &[url, "--people-url", "gateway.invalid", "--selftest"],
            "--people-url: the base URL",
        ),
        (
            &[
                url,
                "--people-url",
                "http://gateway.invalid",
                "--credential",
                "steward=SELFTEST_TOKEN",
            ],
            "use https",
        ),
        (
            &[url, "--credential", "agent=SELFTEST_TOKEN"],
            "not steward, lease-holder or role-holder",
        ),
        (&[url, "--selftest", "--filter", "nope"], "--filter value"),
        (
            &[url, "--selftest", "--list", "core"],
            "cannot be used with",
        ),
        (
            &[url, "--selftest", "--credential", "a=SELFTEST_TOKEN"],
            "cannot be used with",
        ),
        (&[url, "--list", "core", "--list", "core"], "is given twice"),
        (&[], "base URL is missing"),
        (&[url, "--selftest", "--timeout", "0"], "--timeout"),
        (&["gateway.invalid", "--selftest"], "base URL"),
        (&[url, "--credential", TOKEN], "NAME=VARIABLE"),
        (
            &[url, "--credential", "steward=NOT_SET_ANYWHERE"],
            "not set",
        ),
        (
            &[
                "http://gateway.invalid",
                "--credential",
                "steward=SELFTEST_TOKEN",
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
fn without_credentials_only_the_published_threshold_is_read() {
    let server = StandIn::start();
    // I8 needs two base URLs, so it lacks no credential here but cannot be driven.
    for (list, lacking) in [("required", 57), ("core", 39), ("all", 59)] {
        let output = run(&[&server.url, "--list", list]);
        assert_eq!(code(&output), 2, "{output:?}");
        let out = text(&output.stdout);
        assert!(out.contains("not run   C1"), "{out}");
        assert!(out.contains("passed    C21"), "{out}");
        assert!(
            out.contains(&format!("{lacking} without a credential")),
            "{out}"
        );
    }
    let output = run(&[&server.url, "--list", "interface"]);
    assert_eq!(code(&output), 2, "{output:?}");
    let out = text(&output.stdout);
    assert!(out.contains("18 without a credential"), "{out}");
    assert!(out.contains("nothing was checked in: interface"), "{out}");
    let says = "cannot say whether the gateway conforms: 18 tests got no verdict";
    assert!(out.contains(says), "{out}");
    let seen = server.seen();
    assert!(!seen.is_empty());
    for request in seen {
        assert_eq!(request.path, "/v0/published");
        assert_eq!(request.authorization, None);
    }
}

#[test]
fn the_stand_in_may_be_named_by_its_host() {
    let server = StandIn::start();
    let output = run(&[&server.url, "--model-stand-in", "localhost:0"]);
    let err = text(&output.stderr);
    assert!(!err.contains("--model-stand-in"), "{err}");
    assert!(text(&output.stdout).contains("passed    C21"), "{err}");
}

#[test]
fn a_stand_in_host_that_does_not_resolve_is_named_as_that_and_not_repeated() {
    let server = StandIn::start();
    let address = format!("{TOKEN}.invalid:8100");
    let output = run(&[&server.url, "--model-stand-in", &address]);
    let err = text(&output.stderr);
    assert_eq!(code(&output), 2, "{err}");
    assert!(err.contains("the host must resolve"), "{err}");
    assert!(!err.contains(TOKEN), "{err}");
    assert!(server.seen().is_empty());
}

/// The port is taken on the last address `localhost` resolves to, which is its only one on some
/// machines.
#[test]
fn the_stand_in_listens_on_every_address_of_its_host_or_not_at_all() {
    let addresses: Vec<_> = "localhost:0".to_socket_addrs().unwrap().collect();
    let taken = TcpListener::bind(addresses.last().unwrap()).unwrap();
    let address = format!("localhost:{}", taken.local_addr().unwrap().port());
    let server = StandIn::start();
    let output = run(&[&server.url, "--model-stand-in", &address]);
    let err = text(&output.stderr);
    assert_eq!(code(&output), 2, "{err}");
    assert!(
        err.contains("could not listen for the model stand-in"),
        "{err}"
    );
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
        "--people-url <URL>",
        "--model-stand-in <HOST:PORT>",
        "steward, lease-holder or role-holder",
        "[default: required]",
        "[possible values: required, core, interface, reference, all]",
        "every selected test the suite can drive ran and passed",
        "test instance",
        "no_executor",
        "--list",
        "--selftest",
        "--filter <ID>",
        "--format",
        "--timeout <SECONDS>",
        "--run-time",
        "--verbose",
        "Exit status",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "take no credential",
    ] {
        assert!(help.contains(part), "{part} missing from {help}");
    }
}
