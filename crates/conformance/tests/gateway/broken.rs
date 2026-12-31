//! Faults that change an answer whatever the gateway did: a status or an outcome that is wrong for
//! it, and a token where none may be.

use serde_json::{Value, json};

use super::log::written_as;
use super::world::World;
use super::{Arrived, Fault, Form, Leak, Op, Place, Side};

fn operation(arrived: &Arrived) -> Option<Op> {
    let path = arrived.path.as_str();
    let get = arrived.method == "GET";
    if path.starts_with("/v0/calls/") {
        Some(Op::ReadCall)
    } else if path == "/v0/kinds" {
        Some(Op::ListKinds)
    } else if get && path.starts_with("/v0/steward/requests/") {
        Some(Op::ShowRequest)
    } else if get && path == "/v0/steward/agents" {
        Some(Op::ListAgents)
    } else if get && path.starts_with("/v0/steward/agents/") {
        Some(Op::ReadAgent)
    } else if path.ends_with("/retirement") {
        Some(Op::Retirement)
    } else {
        match path {
            "/v0/published" => Some(Op::Published),
            "/v0/steward/spending-cap" => Some(Op::SetCap),
            "/v0/steward/audit/entries" => Some(Op::AuditEntries),
            "/v0/steward/forbidden-attempts" => Some(Op::Attempts),
            "/v0/steward/audit/head" => Some(Op::AuditHead),
            "/v0/steward/audit/verify" => Some(Op::Verify),
            _ => None,
        }
    }
}

pub(super) fn percent(token: &str, upper: bool) -> String {
    let encode = |b: u8| match b {
        b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
        b if b.is_ascii_alphanumeric() => char::from(b).to_string(),
        b if upper => format!("%{b:02X}"),
        b => format!("%{b:02x}"),
    };
    token.bytes().map(encode).collect()
}

pub(super) fn base64(token: &str, url_safe: bool, padded: bool) -> String {
    base64_bytes(token.as_bytes(), url_safe, padded)
}

pub(super) fn base64_bytes(bytes: &[u8], url_safe: bool, padded: bool) -> String {
    let mut alphabet: Vec<char> = ('A'..='Z').chain('a'..='z').chain('0'..='9').collect();
    alphabet.extend(if url_safe { ['-', '_'] } else { ['+', '/'] });
    let (mut out, mut held, mut bits) = (String::new(), 0u32, 0);
    for &byte in bytes {
        held = held << 8 | u32::from(byte);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(alphabet[(held >> bits) as usize & 63]);
        }
    }
    if bits > 0 {
        out.push(alphabet[(held << (6 - bits)) as usize & 63]);
    }
    while padded && out.len() % 4 != 0 {
        out.push('=');
    }
    out
}

fn encoded(token: &str, form: Form) -> String {
    match form {
        Form::PercentUpper => percent(token, true),
        Form::PercentLower => percent(token, false),
        Form::Base64 => base64(token, false, true),
        Form::Base64Unpadded => base64(token, false, false),
        Form::Base64Url => base64(token, true, true),
        Form::Base64UrlUnpadded => base64(token, true, false),
    }
}

/// The same instant written at `+02:00`. The stand-in's hours are early enough not to roll over.
fn shift(time: &mut Value) {
    let Some(text) = time.as_str() else {
        return;
    };
    let hour: u32 = text[11..13].parse().unwrap();
    let rest = text[13..].replace('Z', "+02:00");
    *time = json!(format!("{}{:02}{rest}", &text[..11], hour + 2));
}

fn offset(arrived: &Arrived, place: Place, body: &mut Value) {
    let path = arrived.path.as_str();
    let fields: &[&str] = match place {
        Place::Agent if operation(arrived) == Some(Op::ReadAgent) => &["/expiresAt"],
        Place::Agent if path.starts_with("/v0/calls") => &["/result/agent/expiresAt"],
        Place::Payload if operation(arrived) == Some(Op::ShowRequest) => &["/payload/expiresAt"],
        Place::Lease if path.starts_with("/v0/steward/lease") => &["/now", "/expiresAt"],
        _ => &[],
    };
    for field in fields {
        if let Some(time) = body.pointer_mut(field) {
            shift(time);
        }
    }
}

impl World {
    pub(super) fn broken(&self, arrived: &Arrived, status: &mut u16, body: &mut Value) {
        let asked: Value = serde_json::from_slice(&arrived.body).unwrap_or_default();
        let action = (arrived.path == "/v0/calls").then(|| asked["action"].as_str());
        let matches = |op: Op| match op {
            Op::Call(name) => action == Some(Some(name)),
            // The guard reads the published numbers before any cap.
            Op::Published => self.cap.is_some() && operation(arrived) == Some(op),
            op => operation(arrived) == Some(op),
        };
        for fault in &self.faults {
            match *fault {
                Fault::ServerError(op) if matches(op) => *status = 500,
                Fault::UnknownOutcome(op) if matches(op) => body["outcome"] = json!("pending"),
                Fault::AnswersUnder(name, other) if matches(Op::Call(name)) => *status = other,
                Fault::GivesTimesAtAnOffset(place) => offset(arrived, place, body),
                Fault::EchoesTheMarker(form)
                    if arrived.path.starts_with("/v0/calls")
                        || arrived.path.starts_with("/v0/steward/lease") =>
                {
                    if let (Some(marker), Some(body)) = (&self.marker, body.as_object_mut()) {
                        body.insert("detail".to_owned(), json!(written_as(marker, form)));
                    }
                }
                _ => {}
            }
        }
    }

    /// The body as sent, and a header to add, with whatever token a fault leaks.
    pub(super) fn leak(&self, arrived: &Arrived, body: &mut Value) -> (String, Option<String>) {
        let plain = |body: &Value| match body {
            Value::Null => String::new(),
            body => body.to_string(),
        };
        let leak = self.faults.iter().find_map(|fault| match fault {
            Fault::LeaksAToken(leak) => Some(*leak),
            _ => None,
        });
        let Some(leak) = leak else {
            return (plain(body), None);
        };
        let caller = self.caller(arrived);
        let other = leak == Leak::AnotherAgents;
        let token = self
            .agents
            .iter()
            .filter(|(id, _)| match &caller {
                Some(caller) => (*id == caller) != other,
                None => true,
            })
            .find_map(|(_, agent)| agent.token.clone());
        let Some(token) = token else {
            return (plain(body), None);
        };
        let calls = arrived.path == "/v0/calls";
        let people = arrived.side == Some(Side::People);
        let here = match leak {
            Leak::CallAnswer
            | Leak::Escaped
            | Leak::Encoded(_)
            | Leak::AnotherAgents
            | Leak::Header => calls,
            Leak::ReadCall => arrived.path.starts_with("/v0/calls/"),
            Leak::Kinds => arrived.path == "/v0/kinds",
            Leak::Published => arrived.path == "/v0/published",
            Leak::PeopleKinds => people && arrived.path == "/v0/kinds",
            Leak::PeoplePublished => people && arrived.path == "/v0/published",
            Leak::InCall(name) => {
                let asked: Value = serde_json::from_slice(&arrived.body).unwrap_or_default();
                calls && asked["action"] == name
            }
            Leak::InReadAgent(_) => operation(arrived) == Some(Op::ReadAgent),
        };
        if !here {
            return (plain(body), None);
        }
        if leak == Leak::Header {
            return (plain(body), Some(format!("Bearer {token}")));
        }
        match leak {
            // `aa` sorts before every field of an agent, so it is in the logged excerpt.
            Leak::InReadAgent(form) => body["aa"] = json!(encoded(&token, form)),
            Leak::Encoded(form) => body["detail"] = json!(encoded(&token, form)),
            _ => body["detail"] = json!(token),
        }
        let mut sent = plain(body);
        if leak == Leak::Escaped {
            let first = token.chars().next().unwrap_or_default();
            let escaped = format!("\\u{:04x}{}", u32::from(first), &token[1..]);
            sent = sent.replace(&token, &escaped);
        }
        (sent, None)
    }
}
