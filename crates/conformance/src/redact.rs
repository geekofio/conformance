//! Redaction. `Context::secret` says what it does and does not catch.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::Value;

/// Stands in a logged body for a field declared secret.
const MARKER: &str = "[secret]";

/// Encodes every byte outside RFC 3986's unreserved set.
pub(crate) fn percent(text: &str, upper: bool) -> String {
    text.bytes()
        .map(|b| match b {
            b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            _ if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            _ if upper => format!("%{b:02X}"),
            _ => format!("%{b:02x}"),
        })
        .collect()
}

/// The number tokens of a valid JSON text, as written.
fn number_tokens(json: &str) -> Vec<&str> {
    let bytes = json.as_bytes();
    let (mut at, mut tokens) = (0, Vec::new());
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            b'-' | b'0'..=b'9' => {
                let start = at;
                while at < bytes.len() && b"0123456789+-.eE".contains(&bytes[at]) {
                    at += 1;
                }
                tokens.push(&json[start..at]);
            }
            _ => at += 1,
        }
    }
    tokens
}

#[derive(Default)]
pub(crate) struct Redactor(Mutex<BTreeSet<String>>);

impl Redactor {
    fn secrets(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add(&self, secret: &str) {
        if secret.is_empty() {
            return;
        }
        let mut secrets = self.secrets();
        secrets.insert(secret.to_owned());
        // As `serde_json` writes it and as `{:?}` does, each without the outer quotes.
        let json = Value::from(secret).to_string();
        let debug = format!("{secret:?}");
        let forms = [
            json[1..json.len() - 1].to_owned(),
            debug[1..debug.len() - 1].to_owned(),
            percent(secret, true),
            percent(secret, false),
        ];
        secrets.extend(forms);
    }

    /// Registers how `json` writes each number already registered, which can differ from how
    /// `serde_json` writes it, as `1.50` does from `1.5`.
    pub(crate) fn add_number_spellings(&self, json: &str) {
        for token in number_tokens(json) {
            let known = serde_json::from_str::<Value>(token)
                .is_ok_and(|number| self.secrets().contains(&number.to_string()));
            if known {
                self.add(token);
            }
        }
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
            Value::Null | Value::Bool(_) | Value::Number(_) => self.add(&value.to_string()),
            Value::Array(items) => items.iter().for_each(|item| self.add_all(item)),
            Value::Object(map) => map.iter().for_each(|(key, item)| {
                self.add(key);
                self.add_all(item);
            }),
        }
    }

    /// `text` with every registered value in it replaced by a marker.
    pub(crate) fn mask_matches(&self, text: &str) -> String {
        // Every match is found in the text as given, overlapping ones too. Replacing one secret
        // at a time would let a short one match inside the marker or split a longer one.
        let mut covered = vec![false; text.len()];
        for secret in self.secrets().iter() {
            let step = secret.chars().next().map_or(1, char::len_utf8);
            let mut from = 0;
            while let Some(found) = text[from..].find(secret.as_str()) {
                let start = from + found;
                covered[start..start + secret.len()].fill(true);
                from = start + step;
            }
        }
        let mut redacted = String::new();
        let mut inside = false;
        for (at, c) in text.char_indices() {
            if !covered[at] {
                redacted.push(c);
            } else if !inside {
                redacted.push_str("[redacted]");
            }
            inside = covered[at];
        }
        redacted
    }

    /// Redacts, escapes characters that can rewrite a terminal line, then cuts to `max` characters.
    pub(crate) fn clean(&self, text: &str, max: usize) -> String {
        let redacted = self.mask_matches(text);
        let mut out = String::new();
        for (count, c) in redacted.chars().enumerate() {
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
    fn overlapping_and_very_short_secrets_leave_nothing_behind() {
        let redactor = Redactor::default();
        for secret in ["abcd", "cdef", "aa", "e", "d"] {
            redactor.add(secret);
        }
        assert_eq!(
            redactor.clean("x abcdef aaa x", 100),
            "x [redacted] [redacted] x"
        );
        assert_eq!(redactor.clean("de", 100), "[redacted]");
    }

    #[test]
    fn registers_a_declared_number_as_the_gateway_wrote_it() {
        let redactor = Redactor::default();
        let source = r#"{"code": 7350.50, "text": "\"9.0", "other": 12}"#;
        let mut json: Value = serde_json::from_str(source).unwrap();
        assert!(redactor.mask(&mut json, "/code"));
        redactor.add_number_spellings(source);
        assert_eq!(
            redactor.clean("7350.50 7350.5 12", 100),
            "[redacted] [redacted] 12"
        );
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
    fn scans_over_multi_byte_secrets_and_long_texts() {
        let redactor = Redactor::default();
        redactor.add("é");
        assert_eq!(redactor.clean("ééé", 100), "[redacted]");

        redactor.add("clé-ñ€");
        assert_eq!(redactor.clean("abcclé-ñ€xyz €", 100), "abc[redacted]xyz €");

        redactor.add("zq");
        let filler = "a".repeat(5000);
        assert_eq!(
            redactor.clean(&format!("{filler}zq{filler}zq"), 20_000),
            format!("{filler}[redacted]{filler}[redacted]")
        );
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
