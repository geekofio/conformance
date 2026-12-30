//! A stand-in server on an ephemeral port, on its own thread, gone when dropped.

#![allow(dead_code)]

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use geekofio_conformance::{Config, Context, Registry, Report, Test, TestFuture, run};
use http_body_util::Full;
use hyper::body::{Body, Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::sync::oneshot;

pub async fn report(tests: Vec<Test>, config: &Config) -> Report {
    run(&Registry::new(tests).unwrap(), config).await.unwrap()
}

/// A test body that reads once and expects ok.
pub fn reads<'a>(context: &'a Context<'a>) -> TestFuture<'a> {
    Box::pin(async move {
        let call = context.agents().get("/selftest/ok");
        call.send().await?.expect_status(200)
    })
}

/// The token `/token` hands out.
pub const ISSUED: &str = "issued-token-0123456789";

/// What `/v0/published` says on a test instance.
pub const TEST_INSTANCE: &str = r#"{"approvalThresholdMicros":25000000,"capMicros":null,"legalEntityRecorded":false,"testInstance":true}"#;

/// The answer of a gateway to what it has not built.
pub const NOT_BUILT: &str = r#"{"outcome":"refused","reason":"no_executor"}"#;

/// Reads of `/selftest/settle` that say the call has not ended.
const PENDING_READS: usize = 2;

/// Secrets that JSON cannot write as they are. `/awkward` hands them all out.
pub const AWKWARD: [&str; 4] = [
    "alpha7f3a\nomega9c1e",
    "alpha55d0\tomega4b2a",
    "-----BEGIN KEY-----\nMIIBfake7777\nzzzz8888qqqq\n-----END KEY-----\n",
    "quo\"te5e5e\\back6f6f\u{1}",
];

fn awkward() -> String {
    let keys: Vec<_> = AWKWARD
        .iter()
        .map(|value| serde_json::json!({"value": value}))
        .collect();
    serde_json::json!({"keys": keys, "refreshToken": ISSUED}).to_string()
}

/// JSON escapes a gateway may use though it does not have to.
fn escaped(text: &str) -> String {
    text.replace('/', r"\/")
        .replace('&', r"\u0026")
        .replace('<', r"\u003c")
}

fn percent(text: &str) -> String {
    text.replace(' ', "%20")
        .replace('/', "%2F")
        .replace('&', "%26")
        .replace('<', "%3C")
}

/// A port that was free a moment ago and has no listener.
pub fn closed_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub authorization: Option<String>,
    pub user_agent: Option<String>,
    pub idempotency_key: Option<String>,
    pub content_type: Option<String>,
    pub body_bytes: u64,
}

struct State {
    seen: Mutex<Vec<Seen>>,
    published: (u16, String),
    reads: AtomicUsize,
}

pub struct StandIn {
    pub url: String,
    state: Arc<State>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl StandIn {
    /// A stand-in that says it is a test instance.
    pub fn start() -> Self {
        Self::publishing(200, TEST_INSTANCE)
    }

    /// A stand-in that answers `/v0/published` with `status` and `body`.
    pub fn publishing(status: u16, body: &str) -> Self {
        let state = Arc::new(State {
            seen: Mutex::new(Vec::new()),
            published: (status, body.to_owned()),
            reads: AtomicUsize::new(0),
        });
        let served = state.clone();
        let (address_tx, address_rx) = mpsc::channel::<SocketAddr>();
        let (stop, stopped) = oneshot::channel();
        let thread = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                address_tx.send(listener.local_addr().unwrap()).unwrap();
                tokio::select! {
                    _ = stopped => {}
                    () = async {
                        loop {
                            let (stream, _) = listener.accept().await.unwrap();
                            let state = served.clone();
                            tokio::spawn(async move {
                                let service = service_fn(move |r| answer(r, state.clone()));
                                let _ = http1::Builder::new()
                                    .serve_connection(TokioIo::new(stream), service)
                                    .await;
                            });
                        }
                    } => {}
                }
            });
        });
        let address = address_rx.recv().unwrap();
        StandIn {
            url: format!("http://{address}"),
            state,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.state.seen.lock().unwrap().clone()
    }

    pub fn paths(&self) -> Vec<String> {
        self.seen().into_iter().map(|s| s.path).collect()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.stop.take().map(|stop| stop.send(()));
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

async fn answer(
    request: Request<Incoming>,
    state: Arc<State>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let seen = Seen {
        method: request.method().to_string(),
        path: request.uri().path().to_owned(),
        authorization: header("authorization"),
        user_agent: header("user-agent"),
        idempotency_key: header("idempotency-key"),
        content_type: header("content-type"),
        body_bytes: request.body().size_hint().exact().unwrap_or(0),
    };
    state.seen.lock().unwrap().push(seen.clone());

    // It repeats the Authorization header back, as a careless gateway might.
    let echo = seen.authorization.unwrap_or_default();
    let (status, body) = match seen.path.as_str() {
        "/v0/published" => state.published.clone(),
        "/selftest/ok" | "/base/selftest/ok" | "/selftest/write" => {
            (200, r#"{"ok":true}"#.to_owned())
        }
        "/selftest/refused" => (403, format!(r#"{{"ok":false,"echo":"{echo}"}}"#)),
        "/selftest/not-built" | "/v0/steward/stop" => (501, NOT_BUILT.to_owned()),
        "/v0/calls/not-built" | "/v0/calls" | "/answered/not-built" => (200, NOT_BUILT.to_owned()),
        "/selftest/garbled" => (200, "not json".to_owned()),
        "/forbidden/no-executor" => (403, NOT_BUILT.to_owned()),
        "/other/501" => (
            501,
            r#"{"outcome":"refused","reason":"unavailable"}"#.to_owned(),
        ),
        "/selftest/settle" if seen.method == "POST" => {
            state.reads.store(0, Ordering::SeqCst);
            (202, r#"{"settleSeconds":5}"#.to_owned())
        }
        "/selftest/settle" => {
            let pending = state.reads.fetch_add(1, Ordering::SeqCst) < PENDING_READS;
            let outcome = if pending { "allowed" } else { "done" };
            (200, format!(r#"{{"outcome":"{outcome}"}}"#))
        }
        "/slow" => {
            tokio::time::sleep(Duration::from_secs(30)).await;
            (200, r#"{"ok":true}"#.to_owned())
        }
        "/large" => (200, "x".repeat((1 << 20) + 1)),
        "/huge" => (200, "x".repeat((16 << 20) + 1)),
        "/token" => (201, format!(r#"{{"token":"{ISSUED}"}}"#)),
        "/echo/escaped" => (200, format!(r#"{{"echo":"{}"}}"#, escaped(&echo))),
        "/awkward" => (201, awkward()),
        "/code" => (
            201,
            r#"{"code":{"pin":4829,"rate":73.50},"again":4829,"note":"4829 or 73.50"}"#.to_owned(),
        ),
        "/echo/percent" => (200, format!("seen: {}", percent(&echo))),
        "/text" => (200, "not json".to_owned()),
        "/redirect" => (302, String::new()),
        _ => (404, String::new()),
    };
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = hyper::StatusCode::from_u16(status).unwrap();
    if status == 302 {
        response
            .headers_mut()
            .insert("location", "/selftest/ok".parse().unwrap());
    }
    Ok(response)
}
