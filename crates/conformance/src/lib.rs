//! Runner for the conformance suite of gateways under the geekofio charter, with the 40 core
//! tests, the 19 interface tests and 2 of the 47 reference tests.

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
mod stand_in;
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
