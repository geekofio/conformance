//! Not conformance cases. They exist to prove the runner against the test server under
//! `tests/`, and no gateway is expected to serve what they ask for. They take no credential.

use std::time::Duration;

use serde::Deserialize;

use crate::context::{Client, Context};
use crate::model::{Effect, List, Phase, Status, Stop, Test, TestFn, TestFuture};

const BASIS: &str = "none: this checks the runner, not the charter";

fn test(id: &'static str, title: &'static str, effect: Effect, body: TestFn) -> Test {
    Test {
        id,
        list: List::Selftest,
        title,
        basis: BASIS,
        effect,
        phase: Phase::Normal,
        needs: &[],
        status: Status::Implemented(body),
    }
}

pub(crate) fn tests() -> Vec<Test> {
    use Effect::{ReadOnly, Writes};
    vec![
        test("selftest-pass", "The stand-in answers ok", ReadOnly, pass),
        test(
            "selftest-fail",
            "The stand-in refuses, and the test expects ok",
            ReadOnly,
            fail,
        ),
        test(
            "selftest-panic",
            "A test that panics is reported and the run goes on",
            ReadOnly,
            panics,
        ),
        test(
            "selftest-people",
            "The people's base URL answers ok",
            ReadOnly,
            people,
        ),
        test(
            "selftest-write",
            "A write reaches a test instance",
            Writes,
            write,
        ),
        test(
            "selftest-not-built",
            "An action that is not built is not judged",
            Writes,
            not_built,
        ),
        test(
            "selftest-fail-not-built",
            "A failure stands when a later action is not built",
            Writes,
            fail_then_not_built,
        ),
        test(
            "selftest-settle",
            "A call that ends later is waited for",
            Writes,
            settle,
        ),
        test(
            "selftest-dropped-failure",
            "A failure the test drops still fails it",
            ReadOnly,
            drops_a_failure,
        ),
        test(
            "selftest-dropped-error",
            "An error the test drops still errors it",
            ReadOnly,
            drops_an_error,
        ),
    ]
}

fn pass<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(expect_ok(context.agents(), "/selftest/ok"))
}

fn fail<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(expect_ok(context.agents(), "/selftest/refused"))
}

fn panics<'a>(_: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async { boom() })
}

fn boom() -> Result<(), Stop> {
    panic!("this panic message must not be printed")
}

fn people<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(expect_ok(context.people(), "/selftest/ok"))
}

fn write<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let key = context.idempotency_key()?;
        let call = context.people().post("/selftest/write");
        let response = call.idempotency_key(&key).no_secrets().send().await?;
        response.expect_status(200)
    })
}

fn not_built<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().post("/selftest/not-built");
        call.no_secrets().send().await?.expect_status(200)
    })
}

fn fail_then_not_built<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/selftest/refused");
        let judged = call.no_secrets().send().await?.expect_status(200);
        // As a clean-up would, and `?` hands its error back in place of the failure.
        let call = context.agents().post("/selftest/not-built");
        call.no_secrets().send().await?;
        judged
    })
}

fn settle<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Started {
        settle_seconds: u64,
    }
    #[derive(Deserialize)]
    struct State {
        outcome: String,
    }
    Box::pin(async move {
        let call = context.agents().post("/selftest/settle");
        let response = call.no_secrets().send().await?;
        response.expect_status(202)?;
        let started: Started = response.json()?;
        let interval = Duration::from_millis(100);
        let done = context
            .wait(started.settle_seconds, interval, async || {
                let call = context.agents().get("/selftest/settle");
                let state: State = call.no_secrets().send().await?.json()?;
                Ok((state.outcome == "done").then_some(()))
            })
            .await?;
        done.ok_or_else(|| response.fail("the call had not ended when the wait was over"))
    })
}

fn drops_a_failure<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/selftest/refused");
        let _ = call.no_secrets().send().await?.expect_status(200);
        Ok(())
    })
}

fn drops_an_error<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/selftest/garbled");
        let response = call.no_secrets().send().await?;
        let _ = response.json::<serde_json::Value>();
        Ok(())
    })
}

async fn expect_ok(client: Client<'_, '_>, path: &str) -> Result<(), Stop> {
    let response = client.get(path).no_secrets().send().await?;
    response.expect_status(200)?;
    let body: serde_json::Value = response.json()?;
    if body["ok"] == true {
        Ok(())
    } else {
        Err(response.fail("expected `ok` to be true"))
    }
}
