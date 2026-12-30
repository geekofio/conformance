//! Looks for a secret in an answer as it arrives.

use hyper::HeaderMap;

use crate::credentials::Secret;

/// Whether a header value or the body holds one of the secrets, as written or as a JSON string
/// escapes it. A secret encoded any other way is not found.
pub(crate) fn holds_any(headers: &HeaderMap, body: &[u8], secrets: &[Secret]) -> bool {
    let found = |text: &[u8]| {
        secrets.iter().any(|secret| {
            let secret = secret.expose().as_bytes();
            !secret.is_empty() && text.windows(secret.len()).any(|part| part == secret)
        })
    };
    headers.values().any(|value| found(value.as_bytes()))
        || found(body)
        || json_strings(body).any(|text| found(text.as_bytes()))
}

/// Every string literal in the body, decoded. A repeated key hides none of them.
fn json_strings(body: &[u8]) -> impl Iterator<Item = String> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < body.len() {
            if body[at] != b'"' {
                at += 1;
                continue;
            }
            let start = at;
            at += 1;
            while at < body.len() && body[at] != b'"' {
                at += if body[at] == b'\\' { 2 } else { 1 };
            }
            at += 1;
            let literal = body.get(start..at);
            if let Some(Ok(text)) = literal.map(serde_json::from_slice::<String>) {
                return Some(text);
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_secret_as_written_escaped_or_in_a_header() {
        let secrets = [Secret::new("token-123")];
        let none = HeaderMap::new();
        for body in [
            r#"{"a": "x token-123 y"}"#,
            r#"{"a": "\u0074oken-123"}"#,
            r#"{"\u0074oken-123": 1}"#,
            r#"{"a": "\u0074oken-123", "a": "clean"}"#,
            "not JSON token-123",
        ] {
            assert!(holds_any(&none, body.as_bytes(), &secrets), "{body}");
        }
        for body in [r#"{"a": "token-12", "b": "3"}"#, r#"{"a": "\"#, ""] {
            assert!(!holds_any(&none, body.as_bytes(), &secrets), "{body}");
        }
        let mut headers = HeaderMap::new();
        headers.insert("x-echo", "Bearer token-123".parse().unwrap());
        assert!(holds_any(&headers, b"{}", &secrets));
    }
}
