//! Credentials and redaction. `Context::secret` says what redaction does and does not catch.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use serde_json::Value;

/// Stands in a logged body for a field declared secret.
const MARKER: &str = "[secret]";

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

/// Which `--credential` is wrong, counted from 1. No variant holds text the user typed: a token
/// can be typed as the name, the variable or the value.
#[derive(Debug, PartialEq, Eq)]
pub enum CredentialError {
    Syntax(usize),
    Duplicate(usize),
    Unset(usize),
    Unusable(usize),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (CredentialError::Syntax(position)
        | CredentialError::Duplicate(position)
        | CredentialError::Unset(position)
        | CredentialError::Unusable(position)) = self;
        match position {
            1 => f.write_str("the first --credential")?,
            2 => f.write_str("the second --credential")?,
            3 => f.write_str("the third --credential")?,
            n => write!(f, "--credential number {n}")?,
        }
        match self {
            CredentialError::Syntax(_) => f.write_str(
                " is not NAME=VARIABLE: a name in lowercase letters, digits and `-`, then the \
                 environment variable that holds the value",
            ),
            CredentialError::Duplicate(_) => f.write_str(" repeats an earlier name"),
            CredentialError::Unset(_) => {
                f.write_str(": the environment variable it names is not set or is empty")
            }
            CredentialError::Unusable(_) => write!(
                f,
                ": the value must be at least {MIN_SECRET_LEN} printable ASCII characters with no \
                 spaces"
            ),
        }
    }
}

impl std::error::Error for CredentialError {}

#[derive(Default)]
pub struct Credentials(BTreeMap<String, Secret>);

// The names are text the user typed.
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials([redacted])")
    }
}

impl Credentials {
    /// Reads each `NAME=VARIABLE` pair through `lookup`.
    pub fn from_specs(
        specs: &[String],
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, CredentialError> {
        let mut found = BTreeMap::new();
        for (position, spec) in (1..).zip(specs) {
            let (name, variable) = spec
                .split_once('=')
                .ok_or(CredentialError::Syntax(position))?;
            let name_ok = !name.is_empty()
                && name.len() <= 32
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !name_ok || variable.is_empty() || variable.contains('=') {
                return Err(CredentialError::Syntax(position));
            }
            let value = lookup(variable).unwrap_or_default();
            let value = value.trim();
            if value.is_empty() {
                return Err(CredentialError::Unset(position));
            }
            if value.len() < MIN_SECRET_LEN || !value.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(CredentialError::Unusable(position));
            }
            if found.insert(name.to_owned(), Secret::new(value)).is_some() {
                return Err(CredentialError::Duplicate(position));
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
        // As `serde_json` writes it and as `{:?}` does, each without the outer quotes.
        let json = Value::from(secret).to_string();
        let debug = format!("{secret:?}");
        let forms = [
            json[1..json.len() - 1].to_owned(),
            debug[1..debug.len() - 1].to_owned(),
            percent(secret, true),
            percent(secret, false),
        ];
        secrets.extend(forms.into_iter().filter(|form| form != secret));
        // Longest first, so a secret that contains another is removed whole.
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    }

    /// Replaces what the JSON pointer names with a marker, and registers the text it held. A `*`
    /// segment names every element of an array. False if any part of the pointer names nothing.
    pub(crate) fn mask(&self, json: &mut Value, pointer: &str) -> bool {
        if pointer.is_empty() {
            return self.mask_at(json, &[]);
        }
        let Some(rest) = pointer.strip_prefix('/') else {
            return false;
        };
        let segments: Vec<String> = rest
            .split('/')
            .map(|s| s.replace("~1", "/").replace("~0", "~"))
            .collect();
        self.mask_at(json, &segments)
    }

    fn mask_at(&self, value: &mut Value, segments: &[String]) -> bool {
        let Some((first, rest)) = segments.split_first() else {
            self.add_all(value);
            *value = Value::from(MARKER);
            return true;
        };
        if first == "*" {
            let Some(items) = value.as_array_mut() else {
                return false;
            };
            // Every element is visited: one that lacks the field must not spare the others.
            let mut all_found = true;
            for item in items {
                all_found &= self.mask_at(item, rest);
            }
            return all_found;
        }
        let child = match value {
            Value::Object(map) => map.get_mut(first),
            Value::Array(items) => first.parse().ok().and_then(|i: usize| items.get_mut(i)),
            _ => None,
        };
        child.is_some_and(|child| self.mask_at(child, rest))
    }

    fn add_all(&self, value: &Value) {
        match value {
            Value::String(text) => self.add(text),
            // A short number would redact statuses and counts everywhere.
            Value::Number(n) if n.to_string().len() >= MIN_SECRET_LEN => self.add(&n.to_string()),
            Value::Array(items) => items.iter().for_each(|item| self.add_all(item)),
            Value::Object(map) => map.values().for_each(|item| self.add_all(item)),
            _ => {}
        }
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
        assert_eq!(load("a=V", None).unwrap_err(), CredentialError::Unset(1));
        assert_eq!(
            load("a=V", Some("short")).unwrap_err(),
            CredentialError::Unusable(1)
        );
        let twice = ["a=V".to_owned(), "a=W".to_owned()];
        let error = Credentials::from_specs(&twice, |_| Some("long-enough".into())).unwrap_err();
        assert_eq!(error, CredentialError::Duplicate(2));
        assert_eq!(
            error.to_string(),
            "the second --credential repeats an earlier name"
        );
        let ok = load("a=V", Some("long-enough\n")).unwrap();
        assert_eq!(ok.get("a").unwrap().expose(), "long-enough");
        assert!(!format!("{ok:?}").contains("long-enough"));
    }

    #[test]
    fn redacts_the_forms_json_and_debug_formatting_give_control_characters() {
        let secret = "one\ntwo\t\"three\\\u{1}four";
        let redactor = Redactor::default();
        redactor.add(secret);
        for shown in [
            secret.to_owned(),
            Value::from(secret).to_string(),
            format!("{secret:?}"),
        ] {
            let cleaned = redactor.clean(&shown, 100);
            assert!(!cleaned.contains("two"), "{cleaned}");
        }
    }

    #[test]
    fn masks_by_pointer_and_says_when_a_pointer_names_nothing() {
        let redactor = Redactor::default();
        let mask = |pointer: &str| {
            let mut json = serde_json::json!({
                "a/b": "slash-secret",
                "list": [{"t": "first-secret"}, {"u": 1}, {"t": "third-secret"}],
                "empty": [],
            });
            (redactor.mask(&mut json, pointer), json.to_string())
        };
        assert!(mask("/a~1b").1.contains(r#""a/b":"[secret]""#));
        assert!(mask("/list/0/t").0);
        assert!(mask("/empty/*/t").0);
        let (all, shown) = mask("/list/*/t");
        assert!(!all);
        assert!(!shown.contains("third-secret"), "{shown}");
        for nothing in ["/missing", "list", "/a~1b/c", "/a~1b/*", "/list/9"] {
            assert!(!mask(nothing).0, "{nothing}");
        }
        assert_eq!(mask("").1, r#""[secret]""#);
        assert_eq!(redactor.clean("first-secret", 100), "[redacted]");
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
