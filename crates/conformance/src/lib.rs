//! Runner for the conformance suite of gateways under the geekofio charter, with 35 of the 40
//! core tests and 17 of the 19 interface tests. The other seven cannot be driven yet.

#![forbid(unsafe_code)]

mod call;
mod cases;
mod client;
mod context;
mod credentials;
mod guard;
mod model;
mod redact;
mod report;
mod run;
mod search;
mod selftest;
mod wait;

pub use call::{Call, Response};
pub use client::{BaseUrl, BaseUrlError};
pub use context::{Client, Context};
pub use credentials::{CredentialError, Credentials, Role, Secret};
pub use hyper::Method;
pub use model::{
    Effect, List, Phase, Registry, RegistryError, RequestLine, Status, Stop, Test, TestFn,
    TestFuture,
};
pub use report::{Counts, Incomplete, Outcome, Report, RunTime, SCHEMA_VERSION, TestResult};
pub use run::{Config, LogSink, RunError, run};
