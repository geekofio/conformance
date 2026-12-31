//! One request and its answer.

use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, USER_AGENT};
use hyper::{Method, Request};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::client::{HttpClient, MAX_BODY_BYTES, MAX_BODY_CEILING};
use crate::context::{Context, Record};
use crate::credentials::Secret;
use crate::model::{Effect, RequestLine, Stop};
use crate::search::holds_any;

const USER_AGENT_VALUE: &str = concat!("geekofio-conformance/", env!("CARGO_PKG_VERSION"));

/// Every status openapi.yaml gives an answer.
const STATUSES: [u16; 13] = [
    200, 201, 202, 204, 400, 401, 403, 404, 409, 422, 501, 502, 503,
];

/// One request being built.
pub struct Call<'c, 'a> {
    context: &'c Context<'a>,
    http: &'a HttpClient,
    method: Method,
    path: String,
    token: Option<Secret>,
    key: Option<String>,
    body: Option<Result<Vec<u8>, serde_json::Error>>,
    body_limit: usize,
    secret_fields: Vec<String>,
    no_secrets: bool,
    must_not_hold: Vec<Secret>,
    own_connection: bool,
}

impl<'c, 'a> Call<'c, 'a> {
    pub(crate) fn new(
        context: &'c Context<'a>,
        http: &'a HttpClient,
        method: Method,
        path: &str,
    ) -> Self {
        Call {
            context,
            http,
            method,
            path: path.to_owned(),
            token: None,
            key: None,
            body: None,
            body_limit: MAX_BODY_BYTES,
            secret_fields: Vec::new(),
            no_secrets: false,
            must_not_hold: Vec::new(),
            own_connection: false,
        }
    }

    /// Fails the test if the answer holds one of these, whatever else the answer says.
    pub(crate) fn must_not_hold(mut self, secrets: &[Secret]) -> Self {
        self.must_not_hold.extend_from_slice(secrets);
        self
    }

    /// Sends this request on a connection opened for it, as copies meant to arrive together
    /// are.
    pub(crate) fn own_connection(mut self) -> Self {
        self.own_connection = true;
        self
    }

    pub fn bearer(mut self, token: &Secret) -> Self {
        self.token = Some(token.clone());
        self
    }

    pub fn idempotency_key(mut self, key: &str) -> Self {
        self.key = Some(key.to_owned());
        self
    }

    pub fn json(mut self, body: &impl Serialize) -> Self {
        self.body = Some(serde_json::to_vec(body));
        self
    }

    /// The largest answer to read, 1 MiB unless set here and never over 16 MiB. A longer answer
    /// is an error.
    pub fn body_limit(mut self, bytes: usize) -> Self {
        self.body_limit = bytes.min(MAX_BODY_CEILING);
        self
    }

    /// Declares which fields of the answer are secret, as JSON pointers. A `*` segment names
    /// every element of an array, as in `/keys/*/token`.
    ///
    /// The logged body shows a marker in their place, and their values are redacted from what
    /// is written from then on, within the limits `Context::secret` lists. The body is withheld
    /// if the list is empty or a pointer names nothing. A `*` over an empty array does not count
    /// as naming nothing: there is no element to hide, and the body is logged.
    ///
    /// The runner cannot know that a field nobody declared is secret, and logs it. An author who
    /// is unsure what an answer holds makes neither declaration, so the body is withheld.
    pub fn secret_fields(mut self, pointers: &[&str]) -> Self {
        self.secret_fields
            .extend(pointers.iter().map(|&p| p.to_owned()));
        self
    }

    /// Declares that no field of the answer is secret, so its body may be logged.
    ///
    /// The runner cannot know that a field nobody declared is secret: after this it logs
    /// whatever the gateway sends, redacting only the values `Context::secret` covers. An author
    /// who is unsure what an answer holds makes neither declaration, so the body is withheld.
    pub fn no_secrets(mut self) -> Self {
        self.no_secrets = true;
        self
    }

    /// Sends the request. A 501 `no_executor`, or a 200 one to a call read back, is an error
    /// that leaves the test unjudged. From `stop`, or with 200 to anything else, it fails the
    /// test.
    pub async fn send(self) -> Result<Response<'c>, Stop> {
        let path = self.path.split(['?', '#']).next().unwrap_or_default();
        let line = RequestLine {
            method: self.method.to_string(),
            path: path.to_owned(),
        };
        let record = &self.context.record;
        let errored = |reason: &str| record.note(Stop::errored(reason).at(&line));
        let failed = |reason: &str| record.note(Stop::failed(reason).at(&line));
        let stops = self.method == Method::POST && path == "/v0/steward/stop";
        let reads_a_call = self.method == Method::GET
            && path
                .strip_prefix("/v0/calls/")
                .is_some_and(|id| !id.is_empty() && !id.contains('/'));

        // The test-instance guard rests on this.
        if self.context.effect == Effect::ReadOnly
            && self.method != Method::GET
            && self.method != Method::HEAD
        {
            return Err(errored(
                "a test marked read-only tried to write; this is a bug in the suite",
            ));
        }

        let mut request = Request::builder()
            .method(self.method)
            .header(USER_AGENT, USER_AGENT_VALUE);
        if let Some(token) = &self.token {
            if self.http.exposes_tokens() {
                return Err(errored(
                    "tokens are not sent over plain http except to this machine",
                ));
            }
            let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
                .map_err(|_| errored("the token cannot go in a header"))?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(key) = &self.key {
            request = request.header("Idempotency-Key", key);
        }
        let body = match self.body {
            Some(body) => {
                request = request.header(CONTENT_TYPE, "application/json");
                body.map_err(|_| errored("the test's request body is not valid JSON"))?
            }
            None => Vec::new(),
        };

        let sent = self.http.send(
            request,
            &self.path,
            body,
            self.body_limit,
            self.own_connection,
        );
        match sent.await {
            Ok((status, headers, body)) => {
                self.context
                    .log(&format!("{} {} -> {status}", line.method, line.path));
                // Redaction does not know every encoding, so such a body is never logged.
                if holds_any(&headers, &body, &self.must_not_hold) {
                    self.context.log("body withheld: it holds an agent's token");
                    return Err(failed("the answer holds an agent's token"));
                }
                self.context
                    .log_body(&body, &self.secret_fields, self.no_secrets);
                if says_not_built(&body) {
                    if stops {
                        return Err(failed("`stop` answered `no_executor`, which it never may"));
                    }
                    if status == 501 || (status == 200 && reads_a_call) {
                        let _ = record.not_built.set(line.clone());
                        return Err(Stop::not_built().at(&line));
                    }
                    if status == 200 {
                        return Err(failed(
                            "a 200 answer said `no_executor`, which only a call read back may",
                        ));
                    }
                }
                Ok(Response {
                    status,
                    body,
                    request: line,
                    record,
                })
            }
            Err(reason) => {
                self.context
                    .log(&format!("{} {}: {reason}", line.method, line.path));
                Err(errored(&reason))
            }
        }
    }
}

/// Parses a JSON object. An array is refused, which a derived struct would take field by field,
/// and so is a repeated field.
pub(crate) fn object<T: DeserializeOwned>(body: &[u8]) -> Option<T> {
    if !body.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    serde_json::from_slice(body).ok()
}

/// Whether the answer is a refusal with `no_executor`.
fn says_not_built(body: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Refused {
        outcome: String,
        reason: String,
    }
    object::<Refused>(body).is_some_and(|r| r.outcome == "refused" && r.reason == "no_executor")
}

pub struct Response<'c> {
    pub status: u16,
    body: Vec<u8>,
    request: RequestLine,
    record: &'c Record,
}

impl Response<'_> {
    pub fn fail(&self, reason: impl Into<String>) -> Stop {
        self.record.note(Stop::failed(reason).at(&self.request))
    }

    /// Fails the test unless the status is `status`. The failure counts whatever the test does
    /// next, so a test that only wants to branch reads `status`.
    pub fn expect_status(&self, status: u16) -> Result<(), Stop> {
        if self.status == status {
            Ok(())
        } else {
            Err(self.fail(format!("expected status {status}, got {}", self.status)))
        }
    }

    /// An error if the interface gives no answer such a status, and otherwise like
    /// `expect_status`.
    pub(crate) fn expect_listed(&self, status: u16) -> Result<(), Stop> {
        self.listed_status()?;
        self.expect_status(status)
    }

    pub(crate) fn listed_status(&self) -> Result<(), Stop> {
        if STATUSES.contains(&self.status) {
            Ok(())
        } else {
            let status = self.status;
            Err(self.error(format!("the interface gives no answer the status {status}")))
        }
    }

    /// The test could not tell, because of this answer.
    pub(crate) fn error(&self, reason: impl Into<String>) -> Stop {
        self.record.note(Stop::errored(reason).at(&self.request))
    }

    pub(crate) fn body(&self) -> &[u8] {
        &self.body
    }

    /// The body as JSON. One that does not parse is an error, not a failure.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, Stop> {
        serde_json::from_slice(&self.body).map_err(|_| {
            let reason = format!(
                "the {} response is not the JSON the test expects",
                self.status
            );
            self.record.note(Stop::errored(reason).at(&self.request))
        })
    }
}
