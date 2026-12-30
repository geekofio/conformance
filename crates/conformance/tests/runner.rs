//! Drives `run` with tests of its own against the stand-in.

mod common;

use std::time::{Duration, Instant};

use common::StandIn;
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, List, Outcome, Registry, RegistryError, Report,
    RunError, Status, Stop, Test, TestFn, TestFuture, run,
};
use serde_json::Value;

fn case(id: &'static str, list: List, status: Status) -> Test {
    Test {
        id,
        list,
        title: "a runner test",
        basis: "none",
        status,
    }
}

fn config(url: &str) -> Config {
    Config {
        base: BaseUrl::parse(url).unwrap(),
        lists: vec![List::Core, List::Reference],
        filter: Vec::new(),
        timeout: Duration::from_secs(30),
        credentials: Credentials::default(),
        log: None,
    }
}

async fn report(tests: Vec<Test>, config: &Config) -> Report {
    run(&Registry::new(tests).unwrap(), config).await.unwrap()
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
        context.get("/slow").send().await?;
        Ok(())
    })
}

fn large<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context.get("/large?q=1").send().await?;
        Ok(())
    })
}

fn not_json<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context.get("/text").send().await?.json::<Value>()?;
        Ok(())
    })
}

fn redirected<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move { context.get("/redirect").send().await?.expect_status(200) })
}

fn posts<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        for _ in 0..2 {
            let key = context.idempotency_key()?;
            context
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
        let issued = context.secret("issued-token-0123456789");
        let response = context
            .get("/selftest/refused")
            .bearer(&issued)
            .send()
            .await?;
        let body: Value = response.json()?;
        Err(response.fail(format!("the body was {body}")))
    })
}

fn needs_token<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context.credential("steward")?;
        Ok(())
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
    assert_eq!(one(posts, &server.url).await.exit_code(), 0);
    let seen = server.seen();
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
async fn a_missing_credential_is_errored_and_says_how_to_give_it() {
    let server = StandIn::start();
    let report = one(needs_token, &server.url).await;
    let result = &report.tests[0];
    assert_eq!(result.outcome, Outcome::Errored);
    assert!(
        result
            .reason
            .as_ref()
            .unwrap()
            .ends_with("pass --credential steward=VARIABLE")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_test_that_cannot_be_driven_is_reported_and_does_not_fail_the_run() {
    let server = StandIn::start();
    let waiting = || {
        case(
            "T2",
            List::Reference,
            Status::NotDrivable("no operation yet"),
        )
    };
    let passing = |list| case("T1", list, Status::Implemented(posts));
    let tests = vec![passing(List::Reference), waiting()];
    let mut config = config(&server.url);
    config.lists = vec![List::Reference];
    let both = report(tests, &config).await;
    assert_eq!(both.exit_code(), 0);
    assert!(both.nothing_checked.is_empty());
    assert!(!both.to_text().contains("nothing was checked"));
    assert_eq!(both.tests[1].outcome, Outcome::NotRun);
    assert_eq!(both.tests[1].reason.as_deref(), Some("no operation yet"));
    assert_eq!(both.summary[&List::Reference].not_run, 1);
    assert!(both.to_text().contains("not run  T2"));
    assert!(both.to_text().contains("0 errored, 1 not run"));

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
    let passing = || case("T1", List::Core, Status::Implemented(posts));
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
fn the_shipped_registry_holds_no_conformance_case() {
    let registry = Registry::standard().unwrap();
    assert!(registry.tests().iter().all(|t| t.list == List::Selftest));
}

#[tokio::test(flavor = "current_thread")]
async fn a_stopped_test_without_a_request_has_none() {
    fn stops<'a>(_: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async { Err(Stop::failed("no reason to ask")) })
    }
    let server = StandIn::start();
    let report = one(stops, &server.url).await;
    assert_eq!(report.tests[0].request, None);
    assert_eq!(report.exit_code(), 1);
}
