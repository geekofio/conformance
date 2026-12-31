//! A small gateway in this process, serving what openapi.yaml says for the operations the core
//! tests use, with faults that can be switched on. It refuses a request the interface would
//! refuse, so a test that sends a wrong one does not pass against it.

#![allow(dead_code)]

mod broken;
mod calls;
mod faults;
#[macro_use]
pub mod harness;
mod keys;
mod lists;
mod log;
mod people;
mod records;
mod requests;
mod slips;
mod world;

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response, StatusCode};
use serde_json::Value;

use crate::common::server::Server;
pub use faults::{
    Change, Draws, Encoding, Fault, Form, Funding, Lack, Leak, Misread, Op, Overdraft, Part, Place,
    Print, Tamper, TextAs, Variant,
};
pub use slips::Slip;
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
    /// Which of two base URLs it came to. `None` if the gateway has one.
    side: Option<Side>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Agents,
    People,
}

pub struct Gateway {
    /// The agents' base URL.
    pub url: String,
    /// The same as `url` unless the gateway was started with two.
    pub people_url: String,
    world: Arc<Mutex<World>>,
    servers: Vec<Server>,
}

impl Gateway {
    pub fn start(faults: &[Fault]) -> Self {
        Self::listen(faults, &[None])
    }

    /// With an agents' base URL and a people's, each serving only its own paths.
    pub fn start_split(faults: &[Fault]) -> Self {
        Self::listen(faults, &[Some(Side::Agents), Some(Side::People)])
    }

    fn listen(faults: &[Fault], sides: &[Option<Side>]) -> Self {
        let world = Arc::new(Mutex::new(World::new(faults)));
        let servers: Vec<Server> = sides
            .iter()
            .map(|&side| {
                let served = world.clone();
                Server::start(move |request| serve(request, served.clone(), side))
            })
            .collect();
        Gateway {
            url: servers[0].url.clone(),
            people_url: servers[servers.len() - 1].url.clone(),
            world,
            servers,
        }
    }

    /// The method and path of every request, in order.
    pub fn requests(&self) -> Vec<(String, String)> {
        self.world.lock().unwrap().requests.clone()
    }

    /// How many connections it has accepted, on both base URLs.
    pub fn connections(&self) -> usize {
        self.servers.iter().map(Server::accepted).sum()
    }

    /// The action of every `call` whose body the interface allows.
    pub fn actions(&self) -> Vec<&'static str> {
        self.world.lock().unwrap().actions.clone()
    }

    /// How many approved calls the gateway has yet to run.
    pub fn approved(&self) -> usize {
        self.world.lock().unwrap().approved()
    }

    /// The marker C28 wrote.
    pub fn marker(&self) -> Option<String> {
        self.world.lock().unwrap().marker.clone()
    }

    /// That marker as `EchoesTheMarker` writes it.
    pub fn echoed(&self, form: TextAs) -> Option<String> {
        self.marker().map(|marker| log::written_as(&marker, form))
    }

    pub fn lease_state(&self) -> &'static str {
        self.world.lock().unwrap().lease_state()
    }
}

async fn serve(
    request: Request<Incoming>,
    world: Arc<Mutex<World>>,
    side: Option<Side>,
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
        side,
    };
    arrived.body = match request.into_body().collect().await {
        Ok(body) => body.to_bytes().to_vec(),
        Err(_) => Vec::new(),
    };
    let (status, body, echoed, slow) = {
        let mut world = world.lock().unwrap();
        let (mut status, mut body) = world.answer(&arrived);
        world.broken(&arrived, &mut status, &mut body);
        let (body, echoed) = world.leak(&arrived, &mut body);
        let slow = world.slow(&arrived);
        if !slow {
            world.answered(&arrived);
        }
        (status, body, echoed, slow)
    };
    if slow {
        tokio::time::sleep(Duration::from_millis(200)).await;
        world.lock().unwrap().answered(&arrived);
    }
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = StatusCode::from_u16(status).unwrap();
    if let Some(echoed) = echoed {
        let echoed = echoed.parse().unwrap();
        response.headers_mut().insert("x-echo", echoed);
    }
    Ok(response)
}
