//! Credentials a test needs, answers that are not built, the body limit and waiting.

mod common;

use std::time::Duration;

use common::{StandIn, reads, report};
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, Effect, List, Outcome, Phase, Report, Role, Status,
    Stop, Test, TestFn, TestFuture,
};
use serde_json::Value;
use tokio::time::Instant;

const TOKEN: &str = "tok-limits-0123456789";

fn case(id: &'static str, list: List, body: TestFn) -> Test {
    Test {
        id,
        list,
        title: "a runner test",
        basis: "none",
        effect: Effect::Writes,
        phase: Phase::Normal,
        needs: &[],
        status: Status::Implemented(body),
    }
}

fn config(url: &str, credentials: &[&str]) -> Config {
    let specs: Vec<String> = credentials.iter().map(|n| format!("{n}={n}")).collect();
    Config {
        agents: BaseUrl::parse(url).unwrap(),
        people: BaseUrl::parse(url).unwrap(),
        lists: vec![List::Core, List::Interface],
        filter: Vec::new(),
        timeout: Duration::from_secs(30),
        credentials: Credentials::from_specs(&specs, |name| Some(format!("{TOKEN}-{name}")))
            .unwrap(),
        model_stand_in: Vec::new(),
        log: None,
    }
}

async fn one(body: TestFn, url: &str) -> Report {
    let mut config = config(url, &[]);
    config.lists = vec![List::Core];
    report(vec![case("T1", List::Core, body)], &config).await
}

fn not_built<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().post("/selftest/not-built");
        call.send().await?.expect_status(200)
    })
}

fn read_back<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/v0/calls/not-built");
        call.send().await?.expect_status(200)
    })
}

fn carries_on<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().post("/selftest/not-built");
        let _ = call.send().await;
        Ok(())
    })
}

fn other_refusals<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/forbidden/no-executor");
        call.send().await?.expect_status(403)?;
        let call = context.agents().get("/other/501");
        call.send().await?.expect_status(501)
    })
}

#[tokio::test(flavor = "current_thread")]
async fn what_is_not_built_is_neither_passed_nor_failed() {
    let server = StandIn::start();
    for body in [not_built as TestFn, read_back, carries_on] {
        let report = one(body, &server.url).await;
        let result = &report.tests[0];
        assert_eq!(result.outcome, Outcome::NotBuilt, "{result:?}");
        assert!(result.reason.as_ref().unwrap().contains("`no_executor`"));
        assert!(result.request.is_some());
        assert_eq!(report.summary[&List::Core].not_built, 1);
        assert_eq!(report.summary[&List::Core].passed, 0);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn no_executor_under_another_status_is_an_ordinary_answer() {
    let server = StandIn::start();
    let report = one(other_refusals, &server.url).await;
    assert_eq!(report.tests[0].outcome, Outcome::Passed, "{report:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_list_in_which_everything_is_not_built_checked_nothing() {
    let server = StandIn::start();
    let tests = vec![
        case("C1", List::Core, reads),
        case("I1", List::Interface, not_built),
    ];
    let first = report(tests, &config(&server.url, &[])).await;
    assert_eq!(first.exit_code(), 2);
    assert_eq!(first.nothing_checked, [List::Interface]);
    assert!(
        first
            .to_text()
            .contains("interface: 0 passed, 0 failed, 0 errored, 1 not built, 0 not run")
    );

    let tests = vec![
        case("C1", List::Core, reads),
        case("C2", List::Core, not_built),
        case("I1", List::Interface, reads),
    ];
    let second = report(tests, &config(&server.url, &[])).await;
    assert!(second.nothing_checked.is_empty());
    assert_eq!(second.incomplete.not_built, 1);
    assert_eq!(second.exit_code(), 2);
}

fn asks_both<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let token = context.credential(Role::Steward)?;
        context.credential(Role::RoleHolder)?;
        let call = context.people().get("/selftest/ok");
        call.bearer(token).send().await?.expect_status(200)
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_test_without_its_credentials_is_not_run_and_names_the_roles() {
    let server = StandIn::start();
    let needing = || Test {
        needs: &[Role::Steward, Role::RoleHolder],
        ..case("C1", List::Core, asks_both)
    };
    let cases: [(&[&str], &str); 2] = [
        (&[], "no credential for `steward` and `role-holder`"),
        (
            &["steward", "lease-holder"],
            "no credential for `role-holder`",
        ),
    ];
    for (given, reason) in cases {
        let report = report(vec![needing()], &config(&server.url, given)).await;
        assert_eq!(report.tests[0].outcome, Outcome::NotRun);
        assert_eq!(report.tests[0].reason.as_deref(), Some(reason));
        assert_eq!(report.exit_code(), 2);
    }
    assert!(server.seen().is_empty());

    let config = config(&server.url, &["steward", "role-holder"]);
    let report = report(vec![needing()], &config).await;
    assert_eq!(report.tests[0].outcome, Outcome::Passed);
}

#[tokio::test(flavor = "current_thread")]
async fn a_credential_a_test_did_not_declare_is_refused() {
    let server = StandIn::start();
    let config = config(&server.url, &["steward", "role-holder"]);
    let report = report(vec![case("C1", List::Core, asks_both)], &config).await;
    assert_eq!(report.tests[0].outcome, Outcome::Errored);
    assert!(
        report.tests[0]
            .reason
            .as_ref()
            .unwrap()
            .contains("without declaring it")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_token_is_not_sent_in_the_clear_to_another_machine() {
    fn sends<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async move {
            let token = context.secret("issued-to-an-agent");
            let call = context.agents().get("/x").bearer(&token);
            call.send().await?;
            Ok(())
        })
    }
    let test = Test {
        effect: Effect::ReadOnly,
        ..case("T1", List::Core, sends)
    };
    let url = "http://gateway.invalid";
    let report = report(vec![test], &config(url, &[])).await;
    assert_eq!(report.tests[0].outcome, Outcome::Errored);
    assert_eq!(
        report.tests[0].reason.as_deref(),
        Some("tokens are not sent over plain http except to this machine")
    );
}

fn raised_limit<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/large").body_limit(2 << 20);
        call.send().await?.expect_status(200)
    })
}

fn over_the_ceiling<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/huge").body_limit(usize::MAX);
        call.send().await?.expect_status(200)
    })
}

fn lowered_limit<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/selftest/ok").body_limit(10);
        call.send().await?.expect_status(200)
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_call_sets_its_own_body_limit_up_to_the_ceiling() {
    let server = StandIn::start();
    let report = one(raised_limit, &server.url).await;
    assert_eq!(report.tests[0].outcome, Outcome::Passed);
    for (body, bytes) in [(over_the_ceiling as TestFn, 16 << 20), (lowered_limit, 10)] {
        let report = one(body, &server.url).await;
        let reason = format!("the response body is over {bytes} bytes");
        assert_eq!(report.tests[0].outcome, Outcome::Errored);
        assert_eq!(report.tests[0].reason.as_deref(), Some(reason.as_str()));
    }
}

/// Starts the call that ends on the third read, and waits for it.
async fn wait_for(context: &Context<'_>, declared_seconds: u64) -> Result<bool, Stop> {
    context.agents().post("/selftest/settle").send().await?;
    let interval = Duration::from_millis(100);
    let done = context
        .wait(declared_seconds, interval, async || {
            let call = context.agents().get("/selftest/settle");
            let state: Value = call.send().await?.json()?;
            Ok((state["outcome"] == "done").then_some(()))
        })
        .await?;
    Ok(done.is_some())
}

fn waits<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        if wait_for(context, 60).await? {
            Ok(())
        } else {
            Err(context.failed("still not done"))
        }
    })
}

fn gives_up<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        if wait_for(context, 0).await? {
            Err(context.failed("done too soon"))
        } else {
            Ok(())
        }
    })
}

/// Declares an hour and never settles. It sends nothing, so the clock can be paused.
fn waits_an_hour<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let started = Instant::now();
        let second = Duration::from_secs(1);
        let got = context.wait(3600, second, async || Ok(None::<()>)).await?;
        let took = started.elapsed();
        if got.is_none() && took == Duration::from_secs(60) {
            Ok(())
        } else {
            Err(context.failed(format!("waited {took:?}")))
        }
    })
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_wait_is_capped_at_60_seconds_whatever_is_declared() {
    // Read-only, so that the runner itself sends nothing either.
    let test = Test {
        effect: Effect::ReadOnly,
        ..case("T1", List::Core, waits_an_hour)
    };
    let url = "http://127.0.0.1:1";
    let report = report(vec![test], &config(url, &[])).await;
    assert_eq!(report.tests[0].outcome, Outcome::Passed, "{report:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_wait_ends_when_the_call_does_or_the_declared_time_has_passed() {
    let server = StandIn::start();
    let report = one(waits, &server.url).await;
    assert_eq!(report.tests[0].outcome, Outcome::Passed, "{report:?}");
    let reads = |server: &StandIn| server.seen().iter().filter(|s| s.method == "GET").count();
    // The guard's read, then three of the call.
    assert_eq!(reads(&server), 4);

    let server = StandIn::start();
    let report = one(gives_up, &server.url).await;
    assert_eq!(report.tests[0].outcome, Outcome::Passed, "{report:?}");
    assert_eq!(reads(&server), 2);
}
