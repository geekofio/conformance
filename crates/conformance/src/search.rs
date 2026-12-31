//! Looks for a secret in an answer as it arrives.

use hyper::HeaderMap;

use crate::credentials::Secret;
use crate::redact::percent;

/// Whether a header value or the body holds one of the secrets: as written, percent-encoded or in
/// base64, each also as a JSON string escapes it. A secret encoded any other way is not found, nor
/// is one encoded as part of a longer text.
pub(crate) fn holds_any(headers: &HeaderMap, body: &[u8], secrets: &[Secret]) -> bool {
    let spellings: Vec<String> = secrets
        .iter()
        .flat_map(|secret| spellings(secret.expose()))
        .collect();
    let found = |text: &[u8]| {
        spellings.iter().any(|secret| {
            let secret = secret.as_bytes();
            !secret.is_empty() && text.windows(secret.len()).any(|part| part == secret)
        })
    };
    headers.values().any(|value| found(value.as_bytes()))
        || found(body)
        || json_strings(body).any(|text| found(text.as_bytes()))
}

/// Whether the body holds the text, in any case: as written, percent-encoded wholly or in part, in
/// hex, or in base64 wherever it falls in a longer one, each also as a JSON string escapes it.
pub(crate) fn holds_text(body: &[u8], text: &str) -> bool {
    let plain = text.to_ascii_lowercase();
    let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
    let in_base64: Vec<String> = (0..3)
        .flat_map(|before| {
            [*b"+/", *b"-_"].map(|last| base64_within(text.as_bytes(), before, last))
        })
        .collect();
    let found = |part: &[u8]| {
        let written = String::from_utf8_lossy(part);
        let lower = written.to_ascii_lowercase();
        // What is encoded may itself be percent-encoded.
        let decoded = String::from_utf8_lossy(&percent_decoded(part)).into_owned();
        let in_longer = [&written, decoded.as_str()].iter().any(|text| {
            // Base64 is often broken into lines.
            let joined: String = text.split_ascii_whitespace().collect();
            in_base64.iter().any(|encoded| joined.contains(encoded))
        });
        lower.contains(&plain)
            || decoded.to_ascii_lowercase().contains(&plain)
            || lower.contains(&hex)
            || in_longer
    };
    found(body) || json_strings(body).any(|string| found(string.as_bytes()))
}

/// The characters that base64 gives these bytes alone, when `before` bytes, modulo 3, come first.
fn base64_within(bytes: &[u8], before: usize, last: [u8; 2]) -> String {
    let mut shifted = vec![0; before];
    shifted.extend_from_slice(bytes);
    let encoded = base64(&shifted, last, false);
    let from = (before * 8).div_ceil(6);
    let to = (before + bytes.len()) * 8 / 6;
    encoded[from..to].to_owned()
}

fn percent_decoded(bytes: &[u8]) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escape = bytes
            .get(at + 1..at + 3)
            .filter(|_| bytes[at] == b'%')
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        decoded.push(escape.unwrap_or(bytes[at]));
        at += if escape.is_some() { 3 } else { 1 };
    }
    decoded
}

/// The secret, its two percent-encodings and its four in base64.
pub(crate) fn spellings(secret: &str) -> [String; 7] {
    let bytes = secret.as_bytes();
    [
        secret.to_owned(),
        percent(secret, true),
        percent(secret, false),
        base64(bytes, *b"+/", true),
        base64(bytes, *b"+/", false),
        base64(bytes, *b"-_", true),
        base64(bytes, *b"-_", false),
    ]
}

/// RFC 4648. `last` is the two characters after the letters and digits.
fn base64(bytes: &[u8], last: [u8; 2], padded: bool) -> String {
    let symbol = |value: u8| match value {
        0..=25 => char::from(b'A' + value),
        26..=51 => char::from(b'a' + value - 26),
        52..=61 => char::from(b'0' + value - 52),
        62 => char::from(last[0]),
        _ => char::from(last[1]),
    };
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut group = [0; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let [a, b, c] = group;
        let values = [
            a >> 2,
            (a << 4 | b >> 4) & 63,
            (b << 2 | c >> 6) & 63,
            c & 63,
        ];
        out.extend(values[..=chunk.len()].iter().map(|&value| symbol(value)));
        if padded {
            out.extend(std::iter::repeat_n('=', 3 - chunk.len()));
        }
    }
    out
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

    #[test]
    fn finds_a_text_in_each_form_and_nothing_else() {
        let text = "marker~??~?>-0f9a";
        let within = |before: &str| {
            let longer = format!("{before}{text} and more");
            base64(longer.as_bytes(), *b"+/", true)
        };
        let hex: String = text.bytes().map(|b| format!("{b:02X}")).collect();
        for body in [
            format!(r#"{{"a": "x {text} y"}}"#),
            format!(r#"{{"a": "\u006darker{}"}}"#, &text[6..]),
            text.to_uppercase(),
            "marker~%3F%3f~%3F%3E-0f9a".to_owned(),
            "%6Darker~??~?>-0f9a".to_owned(),
            hex,
            within(""),
            within("a"),
            within("ab"),
            percent(&within("abc"), true),
            base64(text.as_bytes(), *b"-_", false),
        ] {
            assert!(holds_text(body.as_bytes(), text), "{body}");
        }
        for body in ["", "marker~??~?>-0f9", r#"{"a": "marker", "b": "0f9a"}"#] {
            assert!(!holds_text(body.as_bytes(), text), "{body}");
        }
    }

    #[test]
    fn encodes_base64_as_rfc_4648_does() {
        for (bytes, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(bytes.as_bytes(), *b"+/", true), encoded);
        }
        assert_eq!(base64(&[0xfb, 0xff], *b"+/", true), "+/8=");
        assert_eq!(base64(&[0xfb, 0xff], *b"-_", false), "-_8");
    }

    #[test]
    fn finds_each_encoding_of_a_secret() {
        let secrets = [Secret::new("key~??~?>.9")];
        let none = HeaderMap::new();
        for encoded in [
            "key~%3F%3F~%3F%3E.9",
            "key~%3f%3f~%3f%3e.9",
            "a2V5fj8/fj8+Ljk=",
            "a2V5fj8/fj8+Ljk",
            "a2V5fj8_fj8-Ljk=",
            "a2V5fj8_fj8-Ljk",
            // A JSON string may escape the solidus.
            r#""a2V5fj8\/fj8+Ljk=""#,
        ] {
            assert!(holds_any(&none, encoded.as_bytes(), &secrets), "{encoded}");
        }
        assert!(!holds_any(&none, b"a2V5fj8", &secrets));
    }
}
