//! Looks for a secret in an answer as it arrives.

use aws_lc_rs::digest::{SHA256, digest};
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
    let hex = hex(text.as_bytes());
    let in_base64 = in_base64(text);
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

/// Whether the body holds the SHA-256 of the text, or of the text with a newline, in another
/// case or as a JSON string, written in hex or in base64.
pub(crate) fn holds_sha256_of(body: &[u8], text: &str) -> bool {
    let variants = [
        text.to_owned(),
        format!("{text}\n"),
        text.to_lowercase(),
        text.to_uppercase(),
        serde_json::Value::from(text).to_string(),
    ];
    let digests: Vec<_> = variants
        .iter()
        .map(|variant| digest(&SHA256, variant.as_bytes()))
        .collect();
    let in_hex: Vec<String> = digests.iter().map(|d| hex(d.as_ref())).collect();
    // Unpadded, which a padded one begins with.
    let in_base64: Vec<String> = digests
        .iter()
        .flat_map(|d| [*b"+/", *b"-_"].map(|last| base64(d.as_ref(), last, false)))
        .collect();
    let found = |part: &[u8]| {
        let decoded = percent_decoded(part);
        let written = String::from_utf8_lossy(&decoded);
        let lower = written.to_ascii_lowercase();
        let joined: String = written.split_ascii_whitespace().collect();
        in_hex.iter().any(|hex| lower.contains(hex.as_str()))
            || in_base64
                .iter()
                .any(|encoded| joined.contains(encoded.as_str()))
    };
    found(body) || json_strings(body).any(|string| found(string.as_bytes()))
}

/// What base64 makes of the text wherever it falls in a longer one, in both alphabets.
fn in_base64(text: &str) -> Vec<String> {
    (0..3)
        .flat_map(|before| {
            [*b"+/", *b"-_"].map(|last| base64_within(text.as_bytes(), before, last))
        })
        .collect()
}

/// The forms `holds_text` looks for that can be written out: the text and its spellings, its
/// cases, its hex and its base64 within a longer text.
pub(crate) fn text_forms(text: &str) -> Vec<String> {
    let in_hex = hex(text.as_bytes());
    let cases = [
        text.to_ascii_lowercase(),
        text.to_ascii_uppercase(),
        in_hex.to_ascii_uppercase(),
        in_hex,
    ];
    let mut forms = spellings(text).to_vec();
    forms.extend(cases);
    forms.extend(in_base64(text));
    forms
}

/// Lower-case hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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

    /// Digests of `Abc` and its variants, as `shasum -a 256` gives them.
    #[test]
    fn finds_a_sha_256_of_a_text_and_of_its_variants() {
        let found = |body: &str| holds_sha256_of(body.as_bytes(), "Abc");
        for hex in [
            "06d90109c8cce34ec0c776950465421e176f08b831a938b3c6e76cb7bee8790b",
            "74d1a9df6306221a06599489653ab29e78c3a96efe61851c61cae0cd6d6c2579",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "b5d4045c3f466fa91fe2cc6abe79232a1a57cdf104f7a26e716e0a1e2789df78",
            "567b79061d78e3fc2ce9331157801437bac7370e280f3c8ac29893ddcb2d64f7",
        ] {
            assert!(found(&format!(r#"{{"a": "{hex}"}}"#)), "{hex}");
            assert!(found(&hex.to_uppercase()), "{hex}");
        }
        for encoded in [
            "BtkBCcjM407Ax3aVBGVCHhdvCLgxqTizxudst77oeQs=",
            "BtkBCcjM407Ax3aVBGVCHhdvCLgxqTizxudst77oeQs",
            r"BtkBCcjM407Ax3aVBGVCHhdvCLgxqTizxudst77oeQs%3D",
        ] {
            assert!(found(encoded), "{encoded}");
        }
        for body in [
            "",
            "Abc",
            "06d90109c8cce34ec0c776950465421e",
            &"0".repeat(64),
        ] {
            assert!(!found(body), "{body}");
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
