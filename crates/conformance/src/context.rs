use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, USER_AGENT};
use hyper::{Method, Request};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::client::HttpClient;
use crate::credentials::{Credentials, Secret};
use crate::model::{RequestLine, Stop};
use crate::redact::Redactor;

const USER_AGENT_VALUE: &str = concat!("geekofio-conformance/", env!("CARGO_PKG_VERSION"));
const EXCERPT_CHARS: usize = 200;

/// What one test works with.
pub struct Context<'a> {
    pub(crate) id: &'static str,
    pub(crate) client: &'a HttpClient,
    pub(crate) credentials: &'a Credentials,
    pub(crate) redactor: &'a Redactor,
    pub(crate) log: Option<&'a dyn Fn(&str)>,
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

    /// Registers a value to be redacted from every later output, and wraps it for `bearer`.
    ///
    /// This cannot unwrite a log line. A secret that arrives in an answer, such as a new token,
    /// must be declared with `Call::secret_fields` before the request is sent.
    ///
    /// Redaction covers credentials, values given here and values named by `secret_fields`, in
    /// failure reasons, request paths and log lines: each as written, as JSON or `{:?}` escapes
    /// it, and fully percent-encoded in either hex case. It does not catch a secret that comes
    /// back transformed any other way (base64, hashed, reversed, change of case, partly
    /// percent-encoded, escaped twice, other escapes in text that is not JSON), cut short, or
    /// split across fields or lines, or a number written some third way.
    ///
    /// Every key, string, number, boolean and null inside a declared field is registered,
    /// however short. A field that holds `1`, `true` or `null` therefore blanks that text
    /// wherever it appears afterwards.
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

    /// Writes one redacted line to the log, if there is one.
    pub fn log(&self, message: &str) {
        self.write(&self.redactor.clean(message, 2 * EXCERPT_CHARS));
    }

    /// Takes only text that has been cleaned: cleaning twice redacts inside the markers.
    fn write(&self, line: &str) {
        if let Some(log) = self.log {
            log(&format!("{}: {line}", self.id));
        }
    }

    /// Masks and registers the declared fields, then logs an excerpt if the call said what is
    /// safe: every pointer was found, or there is no secret. Saying both says neither.
    fn log_body(&self, body: &[u8], secret_fields: &[String], no_secrets: bool) {
        let mut json: Option<Value> = serde_json::from_slice(body).ok();
        let mut all_found = true;
        for pointer in secret_fields {
            // Every pointer is visited, so that each value found is registered.
            all_found &= json
                .as_mut()
                .is_some_and(|json| self.redactor.mask(json, pointer));
        }
        if !secret_fields.is_empty() && json.is_some() {
            self.redactor
                .add_number_spellings(&String::from_utf8_lossy(body));
        }
        if no_secrets != secret_fields.is_empty() {
            return;
        }
        if !all_found {
            self.log("body withheld: a declared secret field is not there");
            return;
        }
        // Writing JSON out afresh removes optional escapes that would hide a secret.
        let text = match json {
            Some(json) => json.to_string(),
            None => String::from_utf8_lossy(body).into_owned(),
        };
        // Redact the whole body before cutting: a cut could leave part of a secret.
        let excerpt = self.redactor.clean(&text, EXCERPT_CHARS);
        self.write(&format!("body: {excerpt}"));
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
            secret_fields: Vec::new(),
            no_secrets: false,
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
    secret_fields: Vec<String>,
    no_secrets: bool,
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
                self.context
                    .log_body(&body, &self.secret_fields, self.no_secrets);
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
