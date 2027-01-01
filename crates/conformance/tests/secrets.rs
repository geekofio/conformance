//! Drives `run` with a log it can read, and looks for secrets in everything that comes out.

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use common::{AWKWARD, ISSUED, StandIn, closed_url};
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, Effect, List, Outcome, Phase, Registry, Role, Status,
    Test, TestFn, TestFuture, run,
};
use serde_json::Value;

/// Holds the characters that JSON and URLs like to re-encode.
const TOKEN: &str = "tok/7f3a&9c1e<55d0-4b2a9d";

/// Runs one test and gives its outcome and all it wrote: log, text report and JSON report.
async fn everything(body: TestFn, url: &str) -> (Outcome, String) {
    everything_as(Effect::ReadOnly, body, url).await
}

/// As `everything`, for a test that posts.
async fn everything_writing(body: TestFn, url: &str) -> (Outcome, String) {
    everything_as(Effect::Writes, body, url).await
}

async fn everything_as(effect: Effect, body: TestFn, url: &str) -> (Outcome, String) {
    let lines = Rc::new(RefCell::new(String::new()));
    let sink = lines.clone();
    let config = Config {
        agents: BaseUrl::parse(url).unwrap(),
        people: BaseUrl::parse(url).unwrap(),
        lists: vec![List::Core],
        filter: Vec::new(),
        timeout: Duration::from_secs(30),
        credentials: Credentials::from_specs(&["steward=VAR".to_owned()], |_| Some(TOKEN.into()))
            .unwrap(),
        model_stand_in: Vec::new(),
        log: Some(Box::new(move |line| {
            sink.borrow_mut().push_str(line);
            sink.borrow_mut().push('\n');
        })),
    };
    let test = Test {
        id: "T1",
        list: List::Core,
        title: "a secrets test",
        basis: "none",
        effect,
        phase: Phase::Normal,
        needs: &[Role::Steward],
        status: Status::Implemented(body),
    };
    let report = run(&Registry::new(vec![test]).unwrap(), &config)
        .await
        .unwrap();
    let all = lines.borrow().clone() + &report.to_text() + &report.to_json().unwrap();
    (report.tests[0].outcome, all)
}

fn assert_token_absent(all: &str) {
    for part in ["7f3a", "9c1e", "55d0"] {
        assert!(!all.contains(part), "{all}");
    }
}

async fn send<'a>(context: &'a Context<'a>, path: &str) -> TestResult {
    let token = context.credential(Role::Steward)?;
    let call = context.agents().get(path).bearer(token);
    call.no_secrets().send().await?;
    Ok(())
}

type TestResult = Result<(), geekofio_conformance::Stop>;

fn refused<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(send(context, "/selftest/refused"))
}

fn escaped<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(send(context, "/echo/escaped"))
}

fn percent<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(send(context, "/echo/percent"))
}

#[tokio::test(flavor = "current_thread")]
async fn an_escaped_or_percent_encoded_echo_is_redacted() {
    let server = StandIn::start();
    let bodies: [(TestFn, &str); 3] = [
        (refused, r#"body: {"echo":"Bearer [redacted]","ok":false}"#),
        (escaped, r#"body: {"echo":"Bearer [redacted]"}"#),
        (percent, "body: seen: Bearer%20[redacted]"),
    ];
    for (body, expected) in bodies {
        let (outcome, all) = everything(body, &server.url).await;
        assert_eq!(outcome, Outcome::Passed);
        assert!(all.contains(expected), "{all}");
        assert_token_absent(&all);
    }
    let sent = format!("Bearer {TOKEN}");
    let seen = server.seen();
    assert!(
        seen.iter()
            .all(|s| s.authorization.as_deref() == Some(sent.as_str()))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_request_does_not_print_the_credential() {
    let (outcome, all) = everything(refused, &closed_url()).await;
    assert_eq!(outcome, Outcome::Errored);
    assert!(all.contains("could not connect"), "{all}");
    assert_token_absent(&all);
}

fn issued<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let answer = context
            .agents()
            .post("/token")
            .secret_fields(&["/token"])
            .send()
            .await?;
        let body: Value = answer.json()?;
        context.log(&format!("got {body}"));
        Err(answer.fail(format!("the body was {body}")))
    })
}

fn undeclared<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context.agents().post("/token").send().await?;
        Ok(())
    })
}

fn misdeclared<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context
            .agents()
            .post("/token")
            .secret_fields(&["/accessToken"])
            .send()
            .await?;
        Ok(())
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_declared_secret_in_an_answer_is_never_written() {
    let server = StandIn::start();
    let (outcome, all) = everything_writing(issued, &server.url).await;
    assert_eq!(outcome, Outcome::Failed);
    assert!(all.contains(r#"body: {"token":"[secret]"}"#), "{all}");
    assert!(all.contains(r#"got {"token":"[redacted]"}"#), "{all}");
    assert!(!all.contains(ISSUED), "{all}");
}

fn awkward<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let answer = context
            .agents()
            .post("/awkward")
            .secret_fields(&["/keys/*/value", "/refreshToken"])
            .send()
            .await?;
        let body: Value = answer.json()?;
        let mut shown = format!("{body} {body:?}");
        for secret in AWKWARD {
            let parsed = Value::from(secret);
            shown = format!("{secret} {parsed} {secret:?} {shown}");
            context.log(&format!("raw {secret}"));
            context.log(&format!("json {parsed}"));
            context.log(&format!("debug {secret:?}"));
        }
        context.log(&format!("whole {body}"));
        Err(answer.fail(shown))
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_declared_secret_with_control_characters_is_never_written() {
    let server = StandIn::start();
    let (outcome, all) = everything_writing(awkward, &server.url).await;
    assert_eq!(outcome, Outcome::Failed);
    let masked = r#"body: {"keys":[{"value":"[secret]"},{"value":"[secret]"},{"value":"[secret]"},{"value":"[secret]"}],"refreshToken":"[secret]"}"#;
    assert!(all.contains(masked), "{all}");
    assert!(all.contains("raw [redacted]"), "{all}");
    for part in [
        "7f3a",
        "9c1e",
        "55d0",
        "4b2a",
        "BEGIN KEY",
        "MIIBfake",
        "zzzz8888",
        "5e5e",
        "6f6f",
        ISSUED,
    ] {
        assert!(!all.contains(part), "{part} in {all}");
    }
}

fn code<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let answer = context
            .agents()
            .post("/code")
            .secret_fields(&["/code"])
            .send()
            .await?;
        let body: Value = answer.json()?;
        context.log(&format!("again {}", body["again"]));
        Err(answer.fail(format!("got {} and {}", body["again"], body["note"])))
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_declared_number_is_redacted_wherever_else_it_appears() {
    let server = StandIn::start();
    let (outcome, all) = everything_writing(code, &server.url).await;
    assert_eq!(outcome, Outcome::Failed);
    let masked =
        r#"body: {"again":[redacted],"code":"[secret]","note":"[redacted] or [redacted]"}"#;
    assert!(all.contains(masked), "{all}");
    assert!(all.contains("again [redacted]"), "{all}");
    assert!(
        all.contains(r#"got [redacted] and "[redacted] or [redacted]""#),
        "{all}"
    );
    for part in ["4829", "73.5"] {
        assert!(!all.contains(part), "{part} in {all}");
    }
}

fn one_character<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context.secret("e");
        let call = context.agents().get("/selftest/ok");
        call.no_secrets().send().await?;
        Ok(())
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_very_short_secret_leaves_the_marker_whole() {
    let server = StandIn::start();
    let (_, all) = everything(one_character, &server.url).await;
    assert!(all.contains("T1: body: {\"ok\":tru[redacted]}\n"), "{all}");
}

fn empty_list<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().post("/token");
        call.secret_fields(&[]).send().await?;
        Ok(())
    })
}

fn both_declarations<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        context
            .agents()
            .post("/token")
            .secret_fields(&["/token"])
            .no_secrets()
            .send()
            .await?;
        Ok(())
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_body_is_not_logged_unless_the_call_says_what_is_safe() {
    let server = StandIn::start();
    for body in [undeclared, empty_list, both_declarations] {
        let (_, all) = everything_writing(body, &server.url).await;
        assert!(all.contains("POST /token -> 201"), "{all}");
        assert!(!all.contains("body:"), "{all}");
        assert!(!all.contains(ISSUED), "{all}");
    }

    let (_, all) = everything_writing(misdeclared, &server.url).await;
    assert!(all.contains("body withheld"), "{all}");
    assert!(!all.contains(ISSUED), "{all}");
}

fn panics<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let token = context.credential(Role::Steward)?;
        context
            .agents()
            .get("/selftest/ok")
            .bearer(token)
            .send()
            .await?;
        panic!("{TOKEN}")
    })
}

fn panics_before_its_future<'a>(_: &'a Context<'a>) -> TestFuture<'a> {
    panic!("{TOKEN}")
}

#[tokio::test(flavor = "current_thread")]
async fn a_panicking_test_is_errored_and_its_message_is_not_reported() {
    let server = StandIn::start();
    for body in [panics as TestFn, panics_before_its_future] {
        let (outcome, all) = everything(body, &server.url).await;
        assert_eq!(outcome, Outcome::Errored);
        assert!(all.contains("the test panicked"), "{all}");
        assert_token_absent(&all);
    }
}
