//! Faults that change an answer whatever the gateway did: a status or an outcome the interface
//! does not have, and a token where none may be.

use serde_json::{Value, json};

use super::world::World;
use super::{Arrived, Fault, Leak, Op};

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
    } else {
        None
    }
}

impl World {
    pub(super) fn broken(&self, arrived: &Arrived, status: &mut u16, body: &mut Value) {
        let asked: Value = serde_json::from_slice(&arrived.body).unwrap_or_default();
        let action = (arrived.path == "/v0/calls").then(|| asked["action"].as_str());
        let matches = |op: Op| match op {
            Op::Call(name) => action == Some(Some(name)),
            op => operation(arrived) == Some(op),
        };
        for fault in &self.faults {
            match *fault {
                Fault::ServerError(op) if matches(op) => *status = 500,
                Fault::UnknownOutcome(op) if matches(op) => body["outcome"] = json!("pending"),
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
        let here = match leak {
            Leak::CallAnswer | Leak::Escaped | Leak::AnotherAgents | Leak::Header => calls,
            Leak::ReadCall => arrived.path.starts_with("/v0/calls/"),
            Leak::Kinds => arrived.path == "/v0/kinds",
            Leak::Published => arrived.path == "/v0/published",
        };
        if !here {
            return (plain(body), None);
        }
        if leak == Leak::Header {
            return (plain(body), Some(format!("Bearer {token}")));
        }
        body["detail"] = json!(token);
        let mut sent = plain(body);
        if leak == Leak::Escaped {
            let first = token.chars().next().unwrap_or_default();
            let escaped = format!("\\u{:04x}{}", u32::from(first), &token[1..]);
            sent = sent.replace(&token, &escaped);
        }
        (sent, None)
    }
}
