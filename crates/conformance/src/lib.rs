//! Runner for the conformance suite of gateways under the geekofio charter. It has no cases yet.

#![forbid(unsafe_code)]

mod client;
mod context;
mod credentials;
mod model;
mod redact;
mod report;
mod run;
mod selftest;

pub use client::{BaseUrl, BaseUrlError};
pub use context::{Call, Context, Response};
pub use credentials::{CredentialError, Credentials, Secret};
pub use hyper::Method;
pub use model::{
    List, Registry, RegistryError, RequestLine, Status, Stop, Test, TestFn, TestFuture,
};
pub use report::{Counts, Outcome, Report, RunTime, SCHEMA_VERSION, TestResult};
pub use run::{Config, LogSink, RunError, run};
