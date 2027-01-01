//! How many connections a run opens.

mod common;
mod gateway;

use common::{StandIn, report};
use gateway::Gateway;
use gateway::harness::{assert_only, config, outcomes, run_core};
use geekofio_conformance::{
    BaseUrl, Config, Context, Credentials, Effect, List, Outcome, Phase, Registry, Status, Test,
    TestFuture, run,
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
        model_stand_in: Vec::new(),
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

#[tokio::test(flavor = "current_thread")]
async fn each_copy_that_i3_sends_at_once_has_its_own_connection() {
    let gateway = Gateway::start(&[]);
    let mut config = config(&gateway, &["I3"], None);
    config.lists = vec![List::Interface];
    let report = run(&Registry::standard().unwrap(), &config).await.unwrap();
    assert_eq!(outcomes(&report), [("I3", Outcome::Passed)], "{report:#?}");
    // Two fundings of eight copies each, and one connection for the rest at each base URL.
    let connections = gateway.connections();
    assert!(connections >= 2 * 8 + 2, "{connections} connections");
}
