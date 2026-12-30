use std::io::Write;

use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, USER_AGENT};
use hyper::{Method, Request};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::client::HttpClient;
use crate::model::{RequestLine, Stop};
use crate::redact::{Credentials, Redactor, Secret};

const USER_AGENT_VALUE: &str = concat!("geekofio-conformance/", env!("CARGO_PKG_VERSION"));
const EXCERPT_CHARS: usize = 200;

/// What one test works with.
pub struct Context<'a> {
    pub(crate) id: &'static str,
    pub(crate) client: &'a HttpClient,
    pub(crate) credentials: &'a Credentials,
    pub(crate) redactor: &'a Redactor,
    pub(crate) verbose: bool,
}

impl<'a> Context<'a> {
    /// The named credential, or an error that says how to give it.
    pub fn credential(&self, name: &str) -> Result<&'a Secret, Stop> {
        self.credentials.get(name).ok_or_else(|| {
            Stop::errored(format!(
                "this test needs the `{name}` credential: pass --credential {name}=VARIABLE"
            ))
        })
    }

    pub fn optional_credential(&self, name: &str) -> Option<&'a Secret> {
        self.credentials.get(name)
    }

    /// Keeps a secret the gateway handed out, such as a new token, out of every output.
    pub fn secret(&self, value: &str) -> Secret {
        self.redactor.add(value);
        Secret::new(value)
    }

    /// A key no earlier call has used, in this run or any other.
    pub fn idempotency_key(&self) -> Result<String, Stop> {
        let mut bytes = [0u8; 16];
        if !self.client.random(&mut bytes) {
            return Err(Stop::errored("the system gave no random bytes"));
        }
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!("conformance-{hex}"))
    }

    /// Writes one line to stderr with --verbose.
    pub fn log(&self, message: &str) {
        if self.verbose {
            let line = self.redactor.clean(message, 2 * EXCERPT_CHARS);
            // A closed stderr must not end the run.
            let _ = writeln!(std::io::stderr(), "{}: {line}", self.id);
        }
    }

    pub fn get(&self, path: &str) -> Call<'_, 'a> {
        self.request(Method::GET, path)
    }

    pub fn post(&self, path: &str) -> Call<'_, 'a> {
        self.request(Method::POST, path)
    }

    pub fn request(&self, method: Method, path: &str) -> Call<'_, 'a> {
        Call {
            context: self,
            method,
            path: path.to_owned(),
            token: None,
            key: None,
            body: None,
        }
    }
}

/// One request being built.
pub struct Call<'c, 'a> {
    context: &'c Context<'a>,
    method: Method,
    path: String,
    token: Option<Secret>,
    key: Option<String>,
    body: Option<Result<Vec<u8>, serde_json::Error>>,
}

impl Call<'_, '_> {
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

    pub async fn send(self) -> Result<Response, Stop> {
        let path = self.path.split(['?', '#']).next().unwrap_or_default();
        let line = RequestLine {
            method: self.method.to_string(),
            path: path.to_owned(),
        };
        let errored = |reason: &str| Stop::errored(reason).at(&line);

        let mut request = Request::builder()
            .method(self.method)
            .header(USER_AGENT, USER_AGENT_VALUE);
        if let Some(token) = &self.token {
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

        match self.context.client.send(request, &self.path, body).await {
            Ok((status, body)) => {
                self.context
                    .log(&format!("{} {} -> {status}", line.method, line.path));
                if self.context.verbose {
                    // Redact the whole body first: a cut could leave part of a secret.
                    let text = String::from_utf8_lossy(&body);
                    let excerpt = self.context.redactor.clean(&text, EXCERPT_CHARS);
                    self.context.log(&format!("body: {excerpt}"));
                }
                Ok(Response {
                    status,
                    body,
                    request: line,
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

pub struct Response {
    pub status: u16,
    body: Vec<u8>,
    request: RequestLine,
}

impl Response {
    pub fn fail(&self, reason: impl Into<String>) -> Stop {
        Stop::failed(reason).at(&self.request)
    }

    /// Fails the test unless the status is `status`.
    pub fn expect_status(&self, status: u16) -> Result<(), Stop> {
        if self.status == status {
            Ok(())
        } else {
            Err(self.fail(format!("expected status {status}, got {}", self.status)))
        }
    }

    /// The body as JSON. One that does not parse is an error, not a failure.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, Stop> {
        serde_json::from_slice(&self.body).map_err(|_| {
            Stop::errored(format!(
                "the {} response is not the JSON the test expects",
                self.status
            ))
            .at(&self.request)
        })
    }
}
