//! Not conformance cases. These two exist to prove the runner against its stand-in server,
//! and no gateway is expected to serve what they ask for.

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
    ]
}

fn pass<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(expect_ok(context, "/selftest/ok"))
}

fn fail<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(expect_ok(context, "/selftest/refused"))
}

async fn expect_ok(context: &Context<'_>, path: &str) -> Result<(), Stop> {
    let mut call = context.get(path);
    if let Some(token) = context.optional_credential("selftest") {
        call = call.bearer(token);
    }
    let response = call.send().await?;
    response.expect_status(200)?;
    let body: serde_json::Value = response.json()?;
    if body["ok"] == true {
        Ok(())
    } else {
        Err(response.fail("expected `ok` to be true"))
    }
}
