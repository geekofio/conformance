//! Credentials, and the redaction of every string that leaves the runner.
//!
//! Redacted: each credential, each value registered with `Context::secret` or named by
//! `Call::secret_fields`, as written, with JSON's `\"` and `\\` escapes, and fully
//! percent-encoded in either hex case. A logged body that parses as JSON is written out afresh
//! first, so escapes such as `\/` and `\u0026` are redacted too.
//!
//! Not redacted: a secret that comes back transformed any other way (base64, hashed, reversed,
//! change of case, partly percent-encoded, JSON encoded twice, escapes in a body that is not
//! JSON), cut short, or split across fields or lines.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

/// A shorter value would redact ordinary words out of every report.
const MIN_SECRET_LEN: usize = 8;

#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

// No variant carries the environment variable or the value: a pasted token can be either one.
#[derive(Debug, PartialEq, Eq)]
pub enum CredentialError {
    Syntax,
    Duplicate(String),
    Unset(String),
    Unusable(String),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialError::Syntax => f.write_str(
                "--credential takes NAME=VARIABLE: a name in lowercase letters, digits and `-`, \
                 then the environment variable that holds the value",
            ),
            CredentialError::Duplicate(name) => {
                write!(f, "the credential `{name}` is given twice")
            }
            CredentialError::Unset(name) => write!(
                f,
                "credential `{name}`: the environment variable it names is not set or is empty"
            ),
            CredentialError::Unusable(name) => write!(
                f,
                "credential `{name}`: the value must be at least {MIN_SECRET_LEN} printable ASCII \
                 characters with no spaces"
            ),
        }
    }
}

impl std::error::Error for CredentialError {}

#[derive(Debug, Default)]
pub struct Credentials(BTreeMap<String, Secret>);

impl Credentials {
    /// Reads each `NAME=VARIABLE` pair through `lookup`.
    pub fn from_specs(
        specs: &[String],
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, CredentialError> {
        let mut found = BTreeMap::new();
        for spec in specs {
            let (name, variable) = spec.split_once('=').ok_or(CredentialError::Syntax)?;
            let name_ok = !name.is_empty()
                && name.len() <= 32
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !name_ok || variable.is_empty() || variable.contains('=') {
                return Err(CredentialError::Syntax);
            }
            let value = lookup(variable).unwrap_or_default();
            let value = value.trim();
            if value.is_empty() {
                return Err(CredentialError::Unset(name.to_owned()));
            }
            if value.len() < MIN_SECRET_LEN || !value.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(CredentialError::Unusable(name.to_owned()));
            }
            if found.insert(name.to_owned(), Secret::new(value)).is_some() {
                return Err(CredentialError::Duplicate(name.to_owned()));
            }
        }
        Ok(Credentials(found))
    }

    pub fn get(&self, name: &str) -> Option<&Secret> {
        self.0.get(name)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn secrets(&self) -> impl Iterator<Item = &Secret> {
        self.0.values()
    }
}

/// Encodes every byte outside RFC 3986's unreserved set.
fn percent(text: &str, upper: bool) -> String {
    text.bytes()
        .map(|b| match b {
            b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            _ if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            _ if upper => format!("%{b:02X}"),
            _ => format!("%{b:02x}"),
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct Redactor(Mutex<Vec<String>>);

impl Redactor {
    pub(crate) fn add(&self, secret: &str) {
        if secret.is_empty() {
            return;
        }
        let mut secrets = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        secrets.push(secret.to_owned());
        let escaped = secret.replace('\\', "\\\\").replace('"', "\\\"");
        for form in [escaped, percent(secret, true), percent(secret, false)] {
            if form != secret {
                secrets.push(form);
            }
        }
        // Longest first, so a secret that contains another is removed whole.
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    }

    /// Redacts, escapes characters that can rewrite a terminal line, then cuts to `max` characters.
    pub(crate) fn clean(&self, text: &str, max: usize) -> String {
        let mut text = text.to_owned();
        for secret in self.0.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            text = text.replace(secret.as_str(), "[redacted]");
        }
        let mut out = String::new();
        for (count, c) in text.chars().enumerate() {
            if count == max {
                out.push_str("...");
                break;
            }
            let hidden = c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
            if hidden {
                out.extend(c.escape_unicode());
            } else {
                out.push(c);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(spec: &str, value: Option<&str>) -> Result<Credentials, CredentialError> {
        Credentials::from_specs(&[spec.to_owned()], |_| value.map(str::to_owned))
    }

    #[test]
    fn errors_never_repeat_what_was_typed() {
        let pasted = "tok-0123456789abcdef";
        let errors = [
            load(pasted, None).unwrap_err(),
            load(&format!("steward={pasted}"), None).unwrap_err(),
            load("steward=VAR", Some("has a space in it")).unwrap_err(),
        ];
        for error in errors {
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains(pasted), "{shown}");
            assert!(!shown.contains("has a space"), "{shown}");
        }
    }

    #[test]
    fn refuses_unset_short_and_repeated_credentials() {
        assert_eq!(
            load("a=V", None).unwrap_err(),
            CredentialError::Unset("a".into())
        );
        assert_eq!(
            load("a=V", Some("short")).unwrap_err(),
            CredentialError::Unusable("a".into())
        );
        let twice = ["a=V".to_owned(), "a=W".to_owned()];
        assert_eq!(
            Credentials::from_specs(&twice, |_| Some("long-enough".into())).unwrap_err(),
            CredentialError::Duplicate("a".into())
        );
        let ok = load("a=V", Some("long-enough\n")).unwrap();
        assert_eq!(ok.get("a").unwrap().expose(), "long-enough");
        assert!(!format!("{ok:?}").contains("long-enough"));
    }

    #[test]
    fn redacts_percent_encoding_in_either_case() {
        let redactor = Redactor::default();
        redactor.add("ab/cd<ef&gh");
        for echoed in ["ab%2Fcd%3Cef%26gh", "ab%2fcd%3cef%26gh"] {
            assert_eq!(redactor.clean(echoed, 100), "[redacted]");
        }
    }

    #[test]
    fn redacts_before_it_cuts() {
        let redactor = Redactor::default();
        redactor.add("secret-1234");
        redactor.add("secret-1234-and-more");
        assert_eq!(
            redactor.clean("a secret-1234-and-more b", 100),
            "a [redacted] b"
        );
        assert_eq!(redactor.clean("xx secret-1234", 6), "xx [re...");
        redactor.add(r#"pa"ss\word"#);
        assert_eq!(
            redactor.clean(r#"{"t":"pa\"ss\\word"}"#, 100),
            r#"{"t":"[redacted]"}"#
        );
        assert_eq!(redactor.clean("a\u{1b}\u{202e}", 100), "a\\u{1b}\\u{202e}");
    }
}
