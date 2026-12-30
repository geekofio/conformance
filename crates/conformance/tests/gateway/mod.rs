//! A small gateway in this process, serving what openapi.yaml says for the operations the core
//! tests use, with faults that can be switched on. It refuses a request the interface would
//! refuse, so a test that sends a wrong one does not pass against it.

#![allow(dead_code)]

mod broken;
mod calls;
mod faults;
#[macro_use]
pub mod harness;
mod lists;
mod people;
mod requests;
mod world;

use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response, StatusCode};
use serde_json::Value;

use crate::common::server::Server;
pub use faults::{Change, Fault, Leak, Op, Part};
use world::World;

pub const LEASE_HOLDER_TOKEN: &str = "lease-holder-token-5d1e8a4c";
pub const ROLE_HOLDER_TOKEN: &str = "role-holder-token-9b2f7c06";

/// The status and the body. A `Value::Null` body is sent empty.
type Reply = (u16, Value);

struct Arrived {
    method: String,
    path: String,
    query: Option<String>,
    token: Option<String>,
    key: Option<String>,
    body: Vec<u8>,
}

pub struct Gateway {
    pub url: String,
    world: Arc<Mutex<World>>,
    _server: Server,
}

impl Gateway {
    pub fn start(faults: &[Fault]) -> Self {
        let world = Arc::new(Mutex::new(World::new(faults)));
        let served = world.clone();
        let server = Server::start(move |request| serve(request, served.clone()));
        Gateway {
            url: server.url.clone(),
            world,
            _server: server,
        }
    }

    /// The method and path of every request, in order.
    pub fn requests(&self) -> Vec<(String, String)> {
        self.world.lock().unwrap().requests.clone()
    }

    /// The action of every `call` whose body the interface allows.
    pub fn actions(&self) -> Vec<&'static str> {
        self.world.lock().unwrap().actions.clone()
    }

    /// How many approved calls the gateway has yet to run.
    pub fn approved(&self) -> usize {
        self.world.lock().unwrap().approved()
    }

    pub fn lease_state(&self) -> &'static str {
        self.world.lock().unwrap().lease_state()
    }
}

async fn serve(
    request: Request<Incoming>,
    world: Arc<Mutex<World>>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let header = |name: &str| {
        let value = request.headers().get(name)?.to_str().ok()?;
        Some(value.to_owned())
    };
    let mut arrived = Arrived {
        method: request.method().to_string(),
        path: request.uri().path().to_owned(),
        query: request.uri().query().map(str::to_owned),
        token: header("authorization").and_then(|v| v.strip_prefix("Bearer ").map(str::to_owned)),
        key: header("idempotency-key"),
        body: Vec::new(),
    };
    arrived.body = match request.into_body().collect().await {
        Ok(body) => body.to_bytes().to_vec(),
        Err(_) => Vec::new(),
    };
    let (status, body, echoed) = {
        let mut world = world.lock().unwrap();
        let (mut status, mut body) = world.answer(&arrived);
        world.broken(&arrived, &mut status, &mut body);
        let (body, echoed) = world.leak(&arrived, &mut body);
        (status, body, echoed)
    };
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = StatusCode::from_u16(status).unwrap();
    if let Some(echoed) = echoed {
        let echoed = echoed.parse().unwrap();
        response.headers_mut().insert("x-echo", echoed);
    }
    Ok(response)
}
