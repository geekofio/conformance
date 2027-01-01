//! Drives `run` with tests of its own against the stand-in.

mod common;

use std::time::{Duration, Instant};

use common::{ISSUED, StandIn, reads, report};
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, Effect, List, Outcome, Phase, Registry, RegistryError,
    Report, RunError, Status, Test, TestFn, TestFuture, run,
};
use serde_json::Value;

/// A read-only test that needs no credential.
fn case(id: &'static str, list: List, status: Status) -> Test {
    Test {
        id,
        list,
        title: "a runner test",
        basis: "none",
        effect: Effect::ReadOnly,
        phase: Phase::Normal,
        needs: &[],
        status,
    }
}

fn config(url: &str) -> Config {
    Config {
        agents: BaseUrl::parse(url).unwrap(),
        people: BaseUrl::parse(url).unwrap(),
        lists: vec![List::Core, List::Reference],
        filter: Vec::new(),
        timeout: Duration::from_secs(30),
        credentials: Credentials::default(),
        model_stand_in: Vec::new(),
        log: None,
    }
}

async fn one(body: TestFn, url: &str) -> Report {
    let test = case("T1", List::Core, Status::Implemented(body));
    let mut config = config(url);
    config.lists = vec![List::Core];
    report(vec![test], &config).await
}

fn assert_result(report: &Report, outcome: Outcome, reason: &str, path: &str) {
    let result = &report.tests[0];
    assert_eq!(result.outcome, outcome, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(reason));
    assert_eq!(result.request.as_ref().unwrap().path, path);
}

fn slow<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context.agents().get("/slow").send().await?;
        Ok(())
    })
}

fn large<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context.agents().get("/large?q=1").send().await?;
        Ok(())
    })
}

fn not_json<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/text");
        call.send().await?.json::<Value>()?;
        Ok(())
    })
}

fn redirected<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/redirect");
        call.send().await?.expect_status(200)
    })
}

fn posts<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        for _ in 0..2 {
            let key = context.idempotency_key()?;
            context
                .agents()
                .post("/selftest/ok")
                .idempotency_key(&key)
                .json(&serde_json::json!({"a": 1}))
                .send()
                .await?
                .expect_status(200)?;
        }
        Ok(())
    })
}

fn leaks<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let issued = context.secret(ISSUED);
        let response = context
            .agents()
            .get("/selftest/refused")
            .bearer(&issued)
            .send()
            .await?;
        let body: Value = response.json()?;
        Err(response.fail(format!("the body was {body}")))
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_slow_answer_is_errored_not_failed() {
    let server = StandIn::start();
    let mut config = config(&server.url);
    config.timeout = Duration::from_millis(300);
    let started = Instant::now();
    let test = case("T1", List::Core, Status::Implemented(slow));
    let report = report(vec![test], &config).await;
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_result(
        &report,
        Outcome::Errored,
        "no complete answer within 0.3 s",
        "/slow",
    );
    assert_eq!(report.exit_code(), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_it_cannot_use_is_errored() {
    let server = StandIn::start();
    assert_result(
        &one(large, &server.url).await,
        Outcome::Errored,
        "the response body is over 1048576 bytes",
        "/large",
    );
    assert_result(
        &one(not_json, &server.url).await,
        Outcome::Errored,
        "the 200 response is not the JSON the test expects",
        "/text",
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_redirect_is_not_followed() {
    let server = StandIn::start();
    assert_result(
        &one(redirected, &server.url).await,
        Outcome::Failed,
        "expected status 200, got 302",
        "/redirect",
    );
    assert_eq!(server.seen().len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn a_post_carries_json_and_a_fresh_key() {
    let server = StandIn::start();
    let test = Test {
        effect: Effect::Writes,
        ..case("T1", List::Core, Status::Implemented(posts))
    };
    let mut config = config(&server.url);
    config.lists = vec![List::Core];
    assert_eq!(report(vec![test], &config).await.exit_code(), 0);
    let mut seen = server.seen();
    assert_eq!(seen.remove(0).path, "/v0/published");
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].content_type.as_deref(), Some("application/json"));
    assert_eq!(seen[0].body_bytes, 7);
    assert_ne!(seen[0].idempotency_key, seen[1].idempotency_key);
    assert!(seen[0].idempotency_key.is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn a_secret_a_test_puts_in_its_reason_is_redacted() {
    let server = StandIn::start();
    let report = one(leaks, &server.url).await;
    let json = report.to_json().unwrap();
    let all = json + &report.to_text();
    assert!(all.contains("Bearer [redacted]"), "{all}");
    assert!(!all.contains("issued-token"), "{all}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_test_that_cannot_be_driven_is_reported_and_does_not_change_the_status() {
    let server = StandIn::start();
    let waiting = || {
        case(
            "T2",
            List::Reference,
            Status::NotDrivable("no operation yet"),
        )
    };
    let passing = |list| case("T1", list, Status::Implemented(reads));
    let tests = vec![passing(List::Reference), waiting()];
    let mut config = config(&server.url);
    config.lists = vec![List::Reference];
    let both = report(tests, &config).await;
    assert_eq!(both.exit_code(), 0);
    assert_eq!(both.not_drivable, 1);
    assert_eq!(both.incomplete.total(), 0);
    let line = "not checked: 1 of 2 tests cannot be driven\n";
    assert!(both.to_text().contains(line), "{}", both.to_text());
    assert!(!both.to_text().contains("incomplete"));
    let json: Value = serde_json::from_str(&both.to_json().unwrap()).unwrap();
    assert_eq!(json["notDrivable"], 1);
    assert!(both.nothing_checked.is_empty());
    assert!(!both.to_text().contains("nothing was checked"));
    assert_eq!(both.tests[1].outcome, Outcome::NotRun);
    assert_eq!(both.tests[1].reason.as_deref(), Some("no operation yet"));
    assert_eq!(both.summary[&List::Reference].not_run, 1);
    assert!(both.to_text().contains("not run   T2"));
    assert!(both.to_text().contains("0 errored, 0 not built, 1 not run"));

    let alone = report(vec![waiting()], &config).await;
    assert_eq!(alone.exit_code(), 2);
    assert_eq!(alone.nothing_checked, [List::Reference]);
    assert!(
        alone
            .to_text()
            .contains("nothing was checked in: reference")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_list_in_which_nothing_ran_is_named_and_exits_2() {
    let server = StandIn::start();
    let passing = || case("T1", List::Core, Status::Implemented(reads));
    let waiting = case("T2", List::Reference, Status::NotDrivable("none"));
    for tests in [vec![passing(), waiting], vec![passing()]] {
        let report = report(tests, &config(&server.url)).await;
        assert_eq!(report.exit_code(), 2);
        assert_eq!(report.nothing_checked, [List::Reference]);
        assert!(
            report
                .to_text()
                .contains("nothing was checked in: reference")
        );
        let json: Value = serde_json::from_str(&report.to_json().unwrap()).unwrap();
        assert_eq!(json["nothingChecked"], serde_json::json!(["reference"]));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_lists_and_the_filter_choose_by_id() {
    let server = StandIn::start();
    let tests = || {
        ["T1", "T2", "T3"]
            .into_iter()
            .zip([List::Core, List::Core, List::Reference])
            .map(|(id, list)| case(id, list, Status::NotDrivable("none")))
            .collect::<Vec<_>>()
    };
    let ids = |report: &Report| report.tests.iter().map(|t| t.id).collect::<Vec<_>>();
    let mut config = config(&server.url);
    config.lists = vec![List::Reference];
    assert_eq!(ids(&report(tests(), &config).await), ["T3"]);

    config.lists = vec![List::Core];
    config.filter = vec!["T2".into()];
    assert_eq!(ids(&report(tests(), &config).await), ["T2"]);

    // T3 exists, but not in the list asked for.
    config.filter = vec!["T2".into(), "T3".into()];
    let error = run(&Registry::new(tests()).unwrap(), &config)
        .await
        .unwrap_err();
    assert_eq!(error, RunError::UnknownTest);
}

#[tokio::test(flavor = "current_thread")]
async fn a_failure_outranks_an_error_in_the_exit_code() {
    let server = StandIn::start();
    let tests = vec![
        case("T1", List::Core, Status::Implemented(not_json)),
        case("T2", List::Core, Status::Implemented(redirected)),
    ];
    assert_eq!(report(tests, &config(&server.url)).await.exit_code(), 1);
}

#[test]
fn two_tests_with_one_id_are_refused_at_start() {
    let tests = vec![
        case("T1", List::Core, Status::NotDrivable("none")),
        case("T1", List::Reference, Status::NotDrivable("none")),
    ];
    assert_eq!(
        Registry::new(tests).err(),
        Some(RegistryError::DuplicateId("T1"))
    );
}

#[test]
fn the_shipped_cases_are_the_three_lists() {
    let registry = Registry::standard().unwrap();
    let shipped: Vec<_> = registry
        .tests()
        .iter()
        .filter(|t| t.list != List::Selftest)
        .map(|t| (t.list, t.id))
        .collect();
    let count = |wanted: fn(&Status) -> bool| {
        let tests = registry.tests().iter();
        tests.filter(|t| wanted(&t.status)).count()
    };
    assert_eq!(count(|s| matches!(s, Status::Unwritten)), 43);
    // conformance.md lists R10 and R34 as ones the suite cannot drive yet.
    let undriven: Vec<_> = registry
        .tests()
        .iter()
        .filter(|t| matches!(t.status, Status::NotDrivable(_)))
        .map(|t| t.id)
        .collect();
    assert_eq!(undriven, ["R10", "R34"]);
    let stubs: Vec<_> = registry
        .tests()
        .iter()
        .filter(|t| matches!(t.status, Status::NeedsStandIn(_)))
        .map(|t| t.id)
        .collect();
    let marked = [
        "C25", "C36", "C37", "C39", "C40", "I18", "I19", "R29", "R42",
    ];
    assert_eq!(stubs, marked);
    let core = (1..=40).map(|n| (List::Core, format!("C{n}")));
    let interface = (1..=19).map(|n| (List::Interface, format!("I{n}")));
    let reference = (1..=47).map(|n| (List::Reference, format!("R{n}")));
    let expected: Vec<_> = core.chain(interface).chain(reference).collect();
    let shipped: Vec<_> = shipped
        .into_iter()
        .map(|(list, id)| (list, id.to_owned()))
        .collect();
    assert_eq!(shipped, expected);
}

#[tokio::test(flavor = "current_thread")]
async fn a_stopped_test_without_a_request_has_none() {
    fn stops<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async move { Err(context.failed("no reason to ask")) })
    }
    let server = StandIn::start();
    let report = one(stops, &server.url).await;
    assert_eq!(report.tests[0].request, None);
    assert_eq!(report.exit_code(), 1);
}
