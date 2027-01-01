//! The model stand-in of openapi.yaml: the provider a test instance sends its model calls to.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

/// The largest request read. openapi.yaml lets one text be 100,000 characters.
const MAX_REQUEST_BYTES: usize = 1 << 20;

/// How the requests that follow are answered.
#[derive(Default, Clone)]
pub(crate) struct Plan {
    /// The request's `maxTokens` if none is given.
    pub(crate) output_tokens: Option<u64>,
    /// The first request is answered once a second has arrived, on `release`, or after this
    /// long.
    pub(crate) hold_first: Option<Duration>,
    /// The request is read whole and the connection closed with no answer.
    pub(crate) drop_connection: bool,
    /// The text of the reply.
    pub(crate) reply: String,
}

#[derive(Default)]
struct State {
    plan: Plan,
    arrivals: Vec<Instant>,
    /// How many had arrived when the plan was made.
    before_plan: usize,
    released: bool,
}

/// Serves until it is dropped.
pub(crate) struct StandIn {
    state: Arc<Mutex<State>>,
    _serving: JoinSet<()>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl StandIn {
    /// Serves on listeners the caller has bound. It must be called in a tokio runtime.
    pub(crate) fn start(listeners: &[std::net::TcpListener]) -> io::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let mut serving = JoinSet::new();
        for listener in listeners {
            let listener = listener.try_clone()?;
            listener.set_nonblocking(true)?;
            let listener = TcpListener::from_std(listener)?;
            serving.spawn(accept(listener, state.clone()));
        }
        Ok(StandIn {
            state,
            _serving: serving,
        })
    }

    pub(crate) fn plan(&self, plan: Plan) {
        let mut state = lock(&self.state);
        state.before_plan = state.arrivals.len();
        state.released = false;
        state.plan = plan;
    }

    /// Lets a held request be answered.
    pub(crate) fn release(&self) {
        lock(&self.state).released = true;
    }

    /// How long after `mark` each later request arrived.
    pub(crate) fn arrived_since(&self, mark: Instant) -> Vec<Duration> {
        let arrivals = &lock(&self.state).arrivals;
        let later = arrivals.iter().filter(|&&at| at >= mark);
        later.map(|&at| at - mark).collect()
    }
}

async fn accept(listener: TcpListener, state: Arc<Mutex<State>>) {
    let mut connections = JoinSet::new();
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            // Out of descriptors, say. Trying again at once would spin.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        while connections.try_join_next().is_some() {}
        let state = state.clone();
        connections.spawn(async move {
            let service = service_fn(move |request| answer(request, state.clone()));
            // An error here is the gateway's connection ending, or `drop_connection`.
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

async fn held(state: &Mutex<State>, bound: Duration) {
    let since = Instant::now();
    while since.elapsed() < bound {
        let over = {
            let state = lock(state);
            state.released || state.arrivals.len() > state.before_plan + 1
        };
        if over {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn reply(status: u16, body: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = hyper::StatusCode::from_u16(status).unwrap_or_default();
    let json = hyper::header::HeaderValue::from_static("application/json");
    response
        .headers_mut()
        .insert(hyper::header::CONTENT_TYPE, json);
    response
}

/// An error closes the connection with nothing sent.
async fn answer(
    request: Request<Incoming>,
    state: Arc<Mutex<State>>,
) -> Result<Response<Full<Bytes>>, io::Error> {
    if request.method() != Method::POST || request.uri().path() != "/v0/model" {
        return Ok(reply(404, String::new()));
    }
    let (plan, first) = {
        let mut state = lock(&state);
        state.arrivals.push(Instant::now());
        let first = state.arrivals.len() == state.before_plan + 1;
        (state.plan.clone(), first)
    };
    let body = Limited::new(request.into_body(), MAX_REQUEST_BYTES);
    let body = body.collect().await.map_err(io::Error::other)?.to_bytes();
    if let Some(bound) = plan.hold_first.filter(|_| first) {
        held(&state, bound).await;
    }
    if plan.drop_connection {
        return Err(io::Error::other("closed with no answer"));
    }
    let sent: Value = serde_json::from_slice(&body).unwrap_or_default();
    let Some(max_tokens) = sent["maxTokens"].as_u64() else {
        return Ok(reply(400, String::new()));
    };
    let answered = json!({
        "model": sent["model"],
        "stopReason": "end_turn",
        "content": [{"type": "text", "text": plan.reply}],
        // Not nothing, so that a gateway that charges for input shows it.
        "inputTokens": 1_000,
        "outputTokens": plan.output_tokens.unwrap_or(max_tokens),
    });
    Ok(reply(200, answered.to_string()))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use super::*;

    /// Sends one model call from another thread and gives what comes back before the close.
    async fn send(address: std::net::SocketAddr) -> String {
        let sent = tokio::task::spawn_blocking(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            // A listener that is bound and not served takes the connection and never answers.
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let body = r#"{"model":"stand-in","maxTokens":9}"#;
            write!(
                stream,
                "POST /v0/model HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\
                 content-length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut read = String::new();
            let _ = stream.read_to_string(&mut read);
            read
        });
        sent.await.unwrap()
    }

    #[tokio::test]
    async fn answers_as_it_is_told() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stand_in = StandIn::start(std::slice::from_ref(&listener)).unwrap();
        let mark = Instant::now();

        assert!(send(address).await.contains(r#""outputTokens":9"#));

        stand_in.plan(Plan {
            output_tokens: Some(4),
            ..Plan::default()
        });
        assert!(send(address).await.contains(r#""outputTokens":4"#));

        stand_in.plan(Plan {
            drop_connection: true,
            ..Plan::default()
        });
        assert_eq!(send(address).await, "");

        assert_eq!(stand_in.arrived_since(mark).len(), 3);
    }

    #[tokio::test]
    async fn holds_the_first_request_until_a_second_a_release_or_the_bound() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stand_in = StandIn::start(std::slice::from_ref(&listener)).unwrap();
        let hold = |bound| {
            stand_in.plan(Plan {
                hold_first: Some(bound),
                ..Plan::default()
            });
            Instant::now()
        };
        let short = Duration::from_millis(200);
        let long = Duration::from_secs(20);

        let asked = hold(short);
        send(address).await;
        assert!(asked.elapsed() >= short);

        let asked = hold(long);
        tokio::join!(send(address), send(address));
        assert!(asked.elapsed() < long);

        let asked = hold(long);
        tokio::join!(send(address), async {
            tokio::time::sleep(short).await;
            stand_in.release();
        });
        assert!(asked.elapsed() >= short && asked.elapsed() < long);
    }

    #[tokio::test]
    async fn serves_every_listener_it_is_given() {
        let bind = || std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let listeners = [bind(), bind()];
        let stand_in = StandIn::start(&listeners).unwrap();
        let mark = Instant::now();
        for listener in &listeners {
            let address = listener.local_addr().unwrap();
            assert!(send(address).await.contains(r#""outputTokens":9"#));
        }
        assert_eq!(stand_in.arrived_since(mark).len(), 2);
    }
}
