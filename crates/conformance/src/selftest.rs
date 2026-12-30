//! Not conformance cases. They exist to prove the runner against the test server under
//! `tests/`, and no gateway is expected to serve what they ask for. They take no credential.

use crate::context::Context;
use crate::model::{List, Status, Stop, Test, TestFuture};

const BASIS: &str = "none: this checks the runner, not the charter";

pub(crate) fn tests() -> Vec<Test> {
    vec![
        Test {
            id: "selftest-pass",
            list: List::Selftest,
            title: "The stand-in answers ok",
            basis: BASIS,
            status: Status::Implemented(pass),
        },
        Test {
            id: "selftest-fail",
            list: List::Selftest,
            title: "The stand-in refuses, and the test expects ok",
            basis: BASIS,
            status: Status::Implemented(fail),
        },
        Test {
            id: "selftest-panic",
            list: List::Selftest,
            title: "A test that panics is reported and the run goes on",
            basis: BASIS,
            status: Status::Implemented(panics),
        },
    ]
}

fn pass<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(expect_ok(context, "/selftest/ok"))
}

fn fail<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(expect_ok(context, "/selftest/refused"))
}

fn panics<'a>(_: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async { boom() })
}

fn boom() -> Result<(), Stop> {
    panic!("this panic message must not be printed")
}

async fn expect_ok(context: &Context<'_>, path: &str) -> Result<(), Stop> {
    let response = context.get(path).secret_fields(&[]).send().await?;
    response.expect_status(200)?;
    let body: serde_json::Value = response.json()?;
    if body["ok"] == true {
        Ok(())
    } else {
        Err(response.fail("expected `ok` to be true"))
    }
}
