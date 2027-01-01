//! The test-instance guard: a writing test sends nothing unless the gateway declares itself one.

mod common;

use std::time::Duration;

use common::{StandIn, TEST_INSTANCE, closed_url, reads};
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, Effect, List, Method, Outcome, Phase, Registry, Report,
    Status, Test, TestFn, TestFuture, run,
};

fn writes<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().post("/selftest/write");
        call.send().await?.expect_status(200)?;
        let call = context.people().post("/selftest/write");
        call.send().await?.expect_status(200)
    })
}

fn case(id: &'static str, effect: Effect, body: TestFn) -> Test {
    Test {
        id,
        list: List::Core,
        title: "a guard test",
        basis: "none",
        effect,
        phase: Phase::Normal,
        needs: &[],
        status: Status::Implemented(body),
    }
}

async fn report(tests: Vec<Test>, agents: &str, people: &str) -> Report {
    let config = Config {
        agents: BaseUrl::parse(agents).unwrap(),
        people: BaseUrl::parse(people).unwrap(),
        lists: vec![List::Core],
        filter: Vec::new(),
        timeout: Duration::from_secs(30),
        credentials: Credentials::default(),
        model_stand_in: Vec::new(),
        log: None,
    };
    run(&Registry::new(tests).unwrap(), &config).await.unwrap()
}

fn mixed() -> Vec<Test> {
    vec![
        case("W1", Effect::Writes, writes),
        case("R1", Effect::ReadOnly, reads),
        case("W2", Effect::Writes, writes),
    ]
}

/// Both writing tests are not run for `reason`, the read-only one passes, and the gateway saw no
/// write.
fn assert_nothing_written(report: &Report, reason: &str, servers: &[&StandIn]) {
    for result in [&report.tests[0], &report.tests[2]] {
        assert_eq!(result.outcome, Outcome::NotRun, "{result:?}");
        assert_eq!(result.reason.as_deref(), Some(reason));
    }
    assert_eq!(report.tests[1].outcome, Outcome::Passed);
    assert_eq!(report.incomplete.writes_refused, 2);
    assert_eq!(report.exit_code(), 2);
    for server in servers {
        assert!(server.seen().iter().all(|s| s.method == "GET"));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_test_instance_is_written_to_after_one_read_of_its_declaration() {
    let server = StandIn::start();
    let report = report(mixed(), &server.url, &server.url).await;
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.summary[&List::Core].passed, 3);
    let write = "/selftest/write";
    assert_eq!(
        server.paths(),
        ["/v0/published", write, write, "/selftest/ok", write, write]
    );
}

#[tokio::test(flavor = "current_thread")]
async fn no_read_is_made_when_no_test_writes() {
    let server = StandIn::start();
    let tests = vec![case("R1", Effect::ReadOnly, reads)];
    report(tests, &server.url, &server.url).await;
    assert_eq!(server.paths(), ["/selftest/ok"]);
}

#[tokio::test(flavor = "current_thread")]
async fn anything_but_a_plain_yes_means_no_write() {
    const NO: &str = "nothing is written: the gateway says it is not a test instance";
    const UNREADABLE: &str =
        "nothing is written: the answer to GET /v0/published could not be interpreted";
    let cases = [
        (200, r#"{"testInstance":false}"#, NO),
        (200, r#"{"testInstance":"true"}"#, UNREADABLE),
        (200, r#"{"testInstance":1}"#, UNREADABLE),
        (200, r#"{"testInstance":null}"#, UNREADABLE),
        (200, r#"{"test_instance":true}"#, UNREADABLE),
        (200, r#"{}"#, UNREADABLE),
        (200, r#"[true]"#, UNREADABLE),
        (200, "true", UNREADABLE),
        (
            200,
            r#"{"testInstance":false,"testInstance":true}"#,
            UNREADABLE,
        ),
        (200, r#"{"testInstance":true}x"#, UNREADABLE),
        (200, "", UNREADABLE),
        (
            201,
            TEST_INSTANCE,
            "nothing is written: GET /v0/published answered 201",
        ),
        (
            503,
            TEST_INSTANCE,
            "nothing is written: GET /v0/published answered 503",
        ),
        (
            302,
            TEST_INSTANCE,
            "nothing is written: GET /v0/published answered 302",
        ),
        (
            501,
            common::NOT_BUILT,
            "nothing is written: GET /v0/published failed: the gateway answered `no_executor`: it \
             has not built this",
        ),
    ];
    for (status, body, reason) in cases {
        let server = StandIn::publishing(status, body);
        let report = report(mixed(), &server.url, &server.url).await;
        assert_nothing_written(&report, reason, &[&server]);
        // The answer is read once however many tests would write.
        let reads = server
            .paths()
            .iter()
            .filter(|p| *p == "/v0/published")
            .count();
        assert_eq!(reads, 1, "{status} {body}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_too_long_to_read_means_no_write() {
    let long = format!(r#"{{"testInstance":true,"pad":"{}"}}"#, "x".repeat(1 << 20));
    let server = StandIn::publishing(200, &long);
    let report = report(mixed(), &server.url, &server.url).await;
    assert_nothing_written(
        &report,
        "nothing is written: GET /v0/published failed: the response body is over 1048576 bytes",
        &[&server],
    );
}

#[tokio::test(flavor = "current_thread")]
async fn each_of_two_base_urls_must_declare_it() {
    let yes = StandIn::start();
    let no = StandIn::publishing(200, r#"{"testInstance":false}"#);

    let at_people = report(mixed(), &yes.url, &no.url).await;
    assert_nothing_written(
        &at_people,
        "nothing is written, asked at the people's base URL: the gateway says it is not a test \
         instance",
        &[&yes, &no],
    );

    let at_agents = report(mixed(), &no.url, &yes.url).await;
    for result in [&at_agents.tests[0], &at_agents.tests[2]] {
        assert_eq!(result.outcome, Outcome::NotRun);
        assert!(result.reason.as_ref().unwrap().contains("agents' base URL"));
    }
    assert!(
        yes.seen()
            .iter()
            .chain(&no.seen())
            .all(|s| s.method == "GET")
    );

    let closed = report(mixed(), &yes.url, &closed_url()).await;
    assert_eq!(closed.tests[0].outcome, Outcome::NotRun);
}

#[tokio::test(flavor = "current_thread")]
async fn each_client_goes_to_its_own_base_url() {
    let (agents, people) = (StandIn::start(), StandIn::start());
    let tests = vec![case("W1", Effect::Writes, writes)];
    let report = report(tests, &agents.url, &people.url).await;
    assert_eq!(report.exit_code(), 0);
    assert_eq!(agents.paths(), ["/v0/published", "/selftest/write"]);
    assert_eq!(people.paths(), ["/v0/published", "/selftest/write"]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_only_test_cannot_write() {
    let server = StandIn::publishing(200, r#"{"testInstance":false}"#);
    let tests = vec![case("R1", Effect::ReadOnly, writes)];
    let report = report(tests, &server.url, &server.url).await;
    let result = &report.tests[0];
    assert_eq!(result.outcome, Outcome::Errored);
    assert_eq!(
        result.reason.as_deref(),
        Some("a test marked read-only tried to write; this is a bug in the suite")
    );
    assert!(server.seen().is_empty());
}

/// Fails if any of the requests is let through.
fn tries_every_other_method<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        // Methods are case sensitive, so `get` is not GET.
        let lower = Method::from_bytes(b"get").unwrap();
        for method in [Method::PUT, Method::PATCH, Method::DELETE, lower] {
            let call = context.agents().request(method.clone(), "/selftest/write");
            if call.send().await.is_ok() {
                return Err(context.failed(format!("{method} was sent")));
            }
        }
        Ok(())
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_only_test_sends_no_other_method_either() {
    let server = StandIn::start();
    let tests = vec![case("R1", Effect::ReadOnly, tries_every_other_method)];
    let report = report(tests, &server.url, &server.url).await;
    assert_eq!(report.tests[0].outcome, Outcome::Errored, "{report:?}");
    assert!(server.seen().is_empty());
}
