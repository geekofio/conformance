//! A stand-in server on an ephemeral port, on its own thread, gone when dropped.

#![allow(dead_code)]

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use http_body_util::Full;
use hyper::body::{Body, Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::sync::oneshot;

/// The token `/token` hands out.
pub const ISSUED: &str = "issued-token-0123456789";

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

pub struct StandIn {
    pub url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl StandIn {
    pub fn start() -> Self {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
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
                            let log = log.clone();
                            tokio::spawn(async move {
                                let service = service_fn(move |r| answer(r, log.clone()));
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
            seen,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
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
    log: Arc<Mutex<Vec<Seen>>>,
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
    log.lock().unwrap().push(seen.clone());

    // It repeats the Authorization header back, as a careless gateway might.
    let echo = seen.authorization.unwrap_or_default();
    let (status, body) = match seen.path.as_str() {
        "/selftest/ok" | "/base/selftest/ok" => (200, r#"{"ok":true}"#.to_owned()),
        "/selftest/refused" => (403, format!(r#"{{"ok":false,"echo":"{echo}"}}"#)),
        "/slow" => {
            tokio::time::sleep(Duration::from_secs(30)).await;
            (200, r#"{"ok":true}"#.to_owned())
        }
        "/large" => (200, "x".repeat((1 << 20) + 1)),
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
