use std::cell::{OnceCell, RefCell};
use std::time::Duration;

use hyper::Method;
use serde_json::Value;

use crate::call::Call;
use crate::cases::Fixture;
use crate::client::HttpClient;
use crate::credentials::{Credentials, Role, Secret};
use crate::model::{Effect, RequestLine, Stop, StopKind};
use crate::redact::Redactor;
use crate::search::{self, hex};
use crate::stand_in::StandIn;
use crate::wait;

const EXCERPT_CHARS: usize = 200;

/// What one test works with.
pub struct Context<'a> {
    pub(crate) id: &'static str,
    pub(crate) effect: Effect,
    pub(crate) needs: &'static [Role],
    pub(crate) agents: &'a HttpClient,
    pub(crate) people: &'a HttpClient,
    pub(crate) credentials: &'a Credentials,
    pub(crate) redactor: &'a Redactor,
    pub(crate) log: Option<&'a dyn Fn(&str)>,
    pub(crate) record: Record,
    /// The core tests' shared setup, once a test of the run has made it.
    pub(crate) setup: &'a RefCell<Option<Result<Fixture, Stop>>>,
    /// Every agent's token the run has had issued.
    pub(crate) issued: &'a RefCell<Vec<Secret>>,
    /// Every text the run has written and searched the log for.
    pub(crate) written: &'a RefCell<Vec<String>>,
    /// There if the run was given an address for it.
    pub(crate) stand_in: Option<&'a StandIn>,
}

/// What a test has met so far, whatever it then does with it.
#[derive(Default)]
pub(crate) struct Record {
    /// The first request answered `no_executor`.
    pub(crate) not_built: OnceCell<RequestLine>,
    /// What a test that passes did not find.
    pub(crate) note: OnceCell<&'static str>,
    /// The first failure and the first error from before that request.
    pub(crate) failed: OnceCell<Stop>,
    pub(crate) errored: OnceCell<Stop>,
}

impl Record {
    pub(crate) fn note(&self, stop: Stop) -> Stop {
        let cell = match stop.kind {
            StopKind::Failed => &self.failed,
            StopKind::Errored => &self.errored,
            StopKind::NotBuilt | StopKind::CannotRun => return stop,
        };
        if self.not_built.get().is_none() {
            // Only the first is kept.
            let _ = cell.set(stop.clone());
        }
        stop
    }
}

/// Requests to one of the two base URLs.
pub struct Client<'c, 'a> {
    context: &'c Context<'a>,
    http: &'a HttpClient,
}

impl<'c, 'a> Client<'c, 'a> {
    pub fn get(&self, path: &str) -> Call<'c, 'a> {
        self.request(Method::GET, path)
    }

    pub fn post(&self, path: &str) -> Call<'c, 'a> {
        self.request(Method::POST, path)
    }

    pub fn request(&self, method: Method, path: &str) -> Call<'c, 'a> {
        Call::new(self.context, self.http, method, path)
    }
}

impl<'a> Context<'a> {
    /// The agents' base URL.
    pub fn agents(&self) -> Client<'_, 'a> {
        Client {
            context: self,
            http: self.agents,
        }
    }

    /// The people's base URL.
    pub fn people(&self) -> Client<'_, 'a> {
        Client {
            context: self,
            http: self.people,
        }
    }

    /// The gateway answered, and the answer is wrong. `Response::fail` also says which request.
    pub fn failed(&self, reason: impl Into<String>) -> Stop {
        self.record.note(Stop::failed(reason))
    }

    /// The test could not tell whether the gateway is right or wrong.
    pub fn errored(&self, reason: impl Into<String>) -> Stop {
        self.record.note(Stop::errored(reason))
    }

    /// Said with the verdict if the test passes. The first is kept.
    pub(crate) fn note(&self, text: &'static str) {
        let _ = self.record.note.set(text);
    }

    /// How long one request to the gateway may take.
    pub(crate) fn timeout(&self) -> Duration {
        self.agents.timeout()
    }

    pub(crate) fn stand_in(&self) -> Result<&'a StandIn, Stop> {
        self.stand_in.ok_or_else(|| {
            self.errored("the test calls a model without declaring it; this is a bug in the suite")
        })
    }

    /// The token for a role the test declared in `Test::needs`.
    pub fn credential(&self, role: Role) -> Result<&'a Secret, Stop> {
        let name = role.name();
        if !self.needs.contains(&role) {
            return Err(self.errored(format!(
                "the test uses the `{name}` credential without declaring it; this is a bug in the \
                 suite"
            )));
        }
        self.credentials
            .get(role)
            .ok_or_else(|| self.errored(format!("the `{name}` credential was not given")))
    }

    /// Calls `probe` until it gives a value, or gives `None` once the bound has passed.
    ///
    /// The bound is `declared_seconds`, which the test reads from the gateway (`settleSeconds` or
    /// `shortestLeaseSeconds`), and at most the 60 a test instance may declare. A wait whose
    /// requests hang past the runner's ceiling is errored.
    pub async fn wait<T>(
        &self,
        declared_seconds: u64,
        interval: Duration,
        probe: impl AsyncFnMut() -> Result<Option<T>, Stop>,
    ) -> Result<Option<T>, Stop> {
        wait::poll(wait::bound(declared_seconds), interval, probe)
            .await
            .map_err(|stop| self.record.note(stop))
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

    /// Keeps a written text out of every later output: each form of it is redacted, and a
    /// body that holds it in a form that cannot be is not logged.
    pub(crate) fn written_text(&self, text: &str) {
        for form in search::text_forms(text) {
            self.secret(&form);
        }
        self.written.borrow_mut().push(text.to_owned());
    }

    /// A key no earlier call has used, in this run or any other.
    pub fn idempotency_key(&self) -> Result<String, Stop> {
        let mut bytes = [0u8; 16];
        if !self.agents.random(&mut bytes) {
            return Err(self.errored("the system gave no random bytes"));
        }
        Ok(format!("conformance-{}", hex(&bytes)))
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
    pub(crate) fn log_body(&self, body: &[u8], secret_fields: &[String], no_secrets: bool) {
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
        // A written text can come back in a form that masking does not know.
        let masked = self.redactor.mask_matches(&text);
        let mut written = self.written.borrow().clone().into_iter();
        if written.any(|text| search::holds_text(masked.as_bytes(), &text)) {
            let length = body.len();
            self.log(&format!(
                "body withheld: it holds a written text that cannot be masked, {length} bytes"
            ));
            return;
        }
        // Redact the whole body before cutting: a cut could leave part of a secret.
        let excerpt = self.redactor.clean(&text, EXCERPT_CHARS);
        self.write(&format!("body: {excerpt}"));
    }
}
