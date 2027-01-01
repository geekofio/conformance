//! What decides a verdict when a test meets more than one thing, the order tests run in, and
//! when a run is incomplete.

mod common;

use std::time::Duration;

use common::{StandIn, reads, report};
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, Effect, Incomplete, List, Outcome, Phase, Report, Role,
    Status, Test, TestFn, TestFuture,
};
use serde_json::{Value, json};

fn case(id: &'static str, status: Status) -> Test {
    Test {
        id,
        list: List::Core,
        title: "a verdict test",
        basis: "none",
        effect: Effect::Writes,
        phase: Phase::Normal,
        needs: &[],
        status,
    }
}

async fn run_on(tests: Vec<Test>, server: &StandIn) -> Report {
    run_within(Duration::from_secs(30), tests, server).await
}

async fn run_within(timeout: Duration, tests: Vec<Test>, server: &StandIn) -> Report {
    let config = Config {
        agents: BaseUrl::parse(&server.url).unwrap(),
        people: BaseUrl::parse(&server.url).unwrap(),
        lists: vec![List::Core],
        filter: Vec::new(),
        timeout,
        credentials: Credentials::default(),
        model_stand_in: Vec::new(),
        log: None,
    };
    report(tests, &config).await
}

async fn clean_up(context: &Context<'_>) -> Result<(), geekofio_conformance::Stop> {
    context.agents().post("/selftest/not-built").send().await?;
    Ok(())
}

/// The failure is returned, and the clean-up's error is dropped.
fn fails_then_drops<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let response = context.agents().get("/selftest/refused").send().await?;
        let judged = response.expect_status(200);
        let _ = clean_up(context).await;
        judged
    })
}

/// The clean-up's error takes the place of the failure.
fn fails_then_propagates<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let response = context.agents().get("/selftest/refused").send().await?;
        let judged = response.expect_status(200);
        clean_up(context).await?;
        judged
    })
}

fn errs_then_propagates<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let response = context.agents().get("/text").send().await?;
        let judged = response.json::<Value>().map(drop);
        clean_up(context).await?;
        judged
    })
}

fn errs_fails_then_propagates<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let _ = context.errored("the first thing");
        let _ = context.failed("the second thing");
        clean_up(context).await
    })
}

/// What fails after `no_executor` and is not returned may only follow from it.
fn meets_it_first<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let _ = clean_up(context).await;
        let _ = context.failed("nothing was made");
        Ok(())
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_failure_wins_over_not_built_and_not_built_over_an_error() {
    let server = StandIn::start();
    let status = "expected status 200, got 403";
    let cases: [(TestFn, Outcome, &str); 3] = [
        (fails_then_drops, Outcome::Failed, status),
        (fails_then_propagates, Outcome::Failed, status),
        (
            errs_fails_then_propagates,
            Outcome::Failed,
            "the second thing",
        ),
    ];
    for (body, outcome, reason) in cases {
        let report = run_on(vec![case("T1", Status::Implemented(body))], &server).await;
        assert_eq!(report.tests[0].outcome, outcome, "{report:?}");
        assert_eq!(report.tests[0].reason.as_deref(), Some(reason));
        assert_eq!(report.incomplete, Incomplete::default());
    }

    // An error from before `no_executor` does not make the gateway any less without it.
    for body in [meets_it_first as TestFn, errs_then_propagates] {
        let report = run_on(vec![case("T1", Status::Implemented(body))], &server).await;
        assert_eq!(report.tests[0].outcome, Outcome::NotBuilt, "{report:?}");
        assert_eq!(report.incomplete.not_built, 1);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn stop_may_not_answer_no_executor() {
    fn ignores_the_answer<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async move {
            let _ = context.people().post("/v0/steward/stop").send().await;
            Ok(())
        })
    }
    let server = StandIn::start();
    let test = case("T1", Status::Implemented(ignores_the_answer));
    let report = run_on(vec![test], &server).await;
    assert_eq!(report.tests[0].outcome, Outcome::Failed, "{report:?}");
    assert_eq!(
        report.tests[0].reason.as_deref(),
        Some("`stop` answered `no_executor`, which it never may")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_200_no_executor_is_wrong_except_to_a_call_read_back() {
    fn reads_elsewhere<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async move {
            let _ = context.agents().get("/answered/not-built").send().await;
            Ok(())
        })
    }
    fn calls<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async move {
            let _ = context.agents().post("/v0/calls").send().await;
            Ok(())
        })
    }
    let server = StandIn::start();
    for body in [reads_elsewhere as TestFn, calls] {
        let report = run_on(vec![case("T1", Status::Implemented(body))], &server).await;
        assert_eq!(report.tests[0].outcome, Outcome::Failed, "{report:?}");
        assert_eq!(
            report.tests[0].reason.as_deref(),
            Some("a 200 answer said `no_executor`, which only a call read back may")
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_clean_up_call_that_times_out_and_is_dropped_still_errors_the_test() {
    fn drops_a_timeout<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async move {
            let _ = context.agents().get("/slow").send().await;
            Ok(())
        })
    }
    let server = StandIn::start();
    let test = case("T1", Status::Implemented(drops_a_timeout));
    let report = run_within(Duration::from_millis(300), vec![test], &server).await;
    assert_eq!(report.tests[0].outcome, Outcome::Errored, "{report:?}");
    assert_eq!(report.exit_code(), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn untouched_instance_tests_run_first_wherever_they_were_registered() {
    let phased = |id, phase| Test {
        phase,
        ..case(id, Status::Implemented(reads))
    };
    let tests = vec![
        phased("N1", Phase::Normal),
        phased("U1", Phase::Untouched),
        phased("N2", Phase::Normal),
        phased("U2", Phase::Untouched),
    ];
    let server = StandIn::start();
    let report = run_on(tests, &server).await;
    let ids: Vec<&str> = report.tests.iter().map(|t| t.id).collect();
    assert_eq!(ids, ["U1", "U2", "N1", "N2"]);
}

#[tokio::test(flavor = "current_thread")]
async fn an_incomplete_run_says_how_many_and_why_and_a_failure_still_exits_1() {
    let server = StandIn::publishing(200, r#"{"testInstance":false}"#);
    let tests = || {
        let reading = |id, status| Test {
            effect: Effect::ReadOnly,
            ..case(id, status)
        };
        vec![
            reading("R1", Status::Implemented(reads)),
            case("W1", Status::Implemented(reads)),
            Test {
                needs: &[Role::Steward],
                ..reading("R2", Status::Implemented(reads))
            },
            reading("R3", Status::NotDrivable("no operation yet")),
        ]
    };
    let report = run_on(tests(), &server).await;
    assert_eq!(report.exit_code(), 2);
    let lines = "not checked: 1 of 4 tests cannot be driven\n\
                 incomplete: 2 of 4 tests were skipped or not built: 1 may not write to this \
                 gateway, 1 without a credential\n";
    assert!(report.to_text().contains(lines), "{}", report.to_text());
    let json: Value = serde_json::from_str(&report.to_json().unwrap()).unwrap();
    assert_eq!(json["notDrivable"], 1);
    assert_eq!(
        json["incomplete"],
        json!({
            "writesRefused": 1, "missingCredential": 1, "missingStandIn": 0, "notBuilt": 0,
            "unwritten": 0
        })
    );

    let mut failing = tests();
    failing.push(Test {
        effect: Effect::ReadOnly,
        ..case("R4", Status::Implemented(refused))
    });
    assert_eq!(run_on(failing, &server).await.exit_code(), 1);
}

fn posts_unbuilt<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(clean_up(context))
}

#[tokio::test(flavor = "current_thread")]
async fn nothing_a_gateway_answers_makes_a_test_not_drivable() {
    let claim = r#"{"testInstance":false,"notDrivable":true,"reason":"not drivable"}"#;
    let answers = [
        (200, claim),
        (200, common::TEST_INSTANCE),
        (501, common::NOT_BUILT),
        (200, common::NOT_BUILT),
        (404, ""),
        (200, "not drivable"),
    ];
    for (status, body) in answers {
        let server = StandIn::publishing(status, body);
        let tests = [reads as TestFn, refused, posts_unbuilt]
            .into_iter()
            .zip(["T1", "T2", "T3"])
            .map(|(body, id)| case(id, Status::Implemented(body)))
            .collect();
        let report = run_on(tests, &server).await;
        assert_eq!(report.not_drivable, 0, "{status} {body}");
        assert_ne!(report.exit_code(), 0, "{status} {body}");
    }
}

fn refused<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/selftest/refused");
        call.send().await?.expect_status(200)
    })
}

/// The `incomplete` line leaves errored tests to the verdict line, and says so.
#[tokio::test(flavor = "current_thread")]
async fn the_two_counts_of_an_unfinished_run_say_what_each_counts() {
    fn errs<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
        Box::pin(async move { Err(context.errored("cannot tell")) })
    }
    let tests = vec![
        case("C1", Status::Implemented(reads)),
        Test {
            needs: &[Role::RoleHolder],
            ..case("C7", Status::Implemented(reads))
        },
        Test {
            list: List::Interface,
            ..case("I1", Status::Implemented(errs))
        },
    ];
    let server = StandIn::publishing(200, common::TEST_INSTANCE);
    let config = Config {
        agents: BaseUrl::parse(&server.url).unwrap(),
        people: BaseUrl::parse(&server.url).unwrap(),
        lists: vec![List::Core, List::Interface],
        filter: Vec::new(),
        timeout: Duration::from_secs(30),
        credentials: Credentials::default(),
        model_stand_in: Vec::new(),
        log: None,
    };
    let report = report(tests, &config).await;
    let lines = "incomplete: 1 of 3 tests were skipped or not built: 1 without a credential\n\
                 this run cannot say whether the gateway conforms: 2 tests got no verdict\n";
    assert!(report.to_text().contains(lines), "{}", report.to_text());
}
