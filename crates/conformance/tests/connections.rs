//! How many connections a run opens.

mod common;
mod gateway;

use common::{StandIn, report};
use gateway::Gateway;
use gateway::harness::{assert_only, run_core};
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, Effect, List, Outcome, Phase, Status, Test, TestFuture,
};

fn twenty_reads<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        for _ in 0..20 {
            let call = context.agents().get("/selftest/ok");
            call.send().await?.expect_status(200)?;
        }
        Ok(())
    })
}

#[tokio::test(flavor = "current_thread")]
async fn requests_one_after_another_share_a_connection() {
    let server = StandIn::start();
    let test = Test {
        id: "T1",
        list: List::Core,
        title: "a runner test",
        basis: "none",
        effect: Effect::ReadOnly,
        phase: Phase::Normal,
        needs: &[],
        status: Status::Implemented(twenty_reads),
    };
    let url = BaseUrl::parse(&server.url).unwrap();
    let config = Config {
        agents: url.clone(),
        people: url,
        lists: vec![List::Core],
        filter: Vec::new(),
        timeout: std::time::Duration::from_secs(30),
        credentials: Credentials::default(),
        log: None,
    };
    let report = report(vec![test], &config).await;
    assert_eq!(report.tests[0].outcome, Outcome::Passed, "{report:?}");
    assert_eq!(server.seen().len(), 20);
    assert_eq!(server.connections(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn a_core_run_opens_far_fewer_connections_than_it_sends_requests() {
    let gateway = Gateway::start(&[]);
    let report = run_core(&gateway, &[], None).await;
    assert_only(&report, &[], Outcome::Passed);
    let (requests, connections) = (gateway.requests().len(), gateway.connections());
    assert!(
        connections * 20 < requests,
        "{connections} connections for {requests} requests"
    );
}
