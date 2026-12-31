//! `Idempotency-Key`: the same request under the same key is answered as the first was and does
//! nothing more, and another request under it is refused.

use serde_json::{Value, json};

use super::world::{World, refused};
use super::{Arrived, Fault, Reply, Slip};

pub(super) struct Kept {
    request: String,
    /// `None` until the gateway has answered.
    reply: Option<Reply>,
    pub(super) answered: bool,
}

fn request(arrived: &Arrived) -> String {
    let body: Value = serde_json::from_slice(&arrived.body).unwrap_or_default();
    format!("{} {} {body}", arrived.method, arrived.path)
}

fn used(arrived: &Arrived) -> (Option<String>, String) {
    let key = arrived.key.clone().unwrap_or_default();
    (arrived.token.clone(), key)
}

impl World {
    fn slips(&self, slip: Slip) -> bool {
        self.has(Fault::Slips(slip))
    }

    /// `Ok` if the request is to be carried out, and otherwise the answer to it.
    pub(super) fn take_key(&mut self, arrived: &Arrived) -> Result<(), Reply> {
        if arrived.key.is_none() {
            return if self.slips(Slip::TakesACallWithNoKey) && arrived.path == "/v0/calls" {
                Ok(())
            } else {
                Err(refused(400, "malformed_request"))
            };
        }
        let sent = request(arrived);
        let Some(kept) = self.keys.get(&used(arrived)) else {
            let kept = Kept {
                request: sent,
                reply: None,
                answered: false,
            };
            self.keys.insert(used(arrived), kept);
            return Ok(());
        };
        let (same, answered) = (kept.request == sent, kept.answered);
        let Some(reply) = kept.reply.clone() else {
            return Err(refused(409, "idempotency_conflict"));
        };
        if !same {
            if self.slips(Slip::TakesAnotherRequestUnderAKey) {
                return Ok(());
            }
            if !self.slips(Slip::AnswersAUsedKeyAsTheFirst) {
                return Err(refused(409, "idempotency_conflict"));
            }
        }
        // Its whole answer is a token.
        if arrived.path.ends_with("/credential") {
            return Err(refused(409, "conflict"));
        }
        let calls = arrived.path == "/v0/calls";
        if calls && self.is_funding(arrived) && self.slips(Slip::FilesACallForEachCopy) {
            return Ok(());
        }
        if !answered && self.is_funding(arrived) {
            if self.slips(Slip::AnswersCopiesInFlightUnavailable) {
                return Err(refused(503, "unavailable"));
            }
            if self.slips(Slip::AnswersCopiesInFlightUnreadable) {
                return Err(refused(503, "ledger_unreadable"));
            }
            if self.slips(Slip::AnswersCopiesInFlightWithAConflict) {
                return Err(refused(409, "conflict"));
            }
        }
        let slip = if calls {
            Slip::FundsSubordinateCopiesInFlight
        } else {
            Slip::FundsAgentCopiesInFlight
        };
        if !answered && self.is_funding(arrived) && self.slips(slip) {
            return Ok(());
        }
        Err(self.again(arrived, reply))
    }

    fn is_funding(&self, arrived: &Arrived) -> bool {
        let body: Value = serde_json::from_slice(&arrived.body).unwrap_or_default();
        arrived.path.ends_with("/funding") || body["action"] == "fundSubordinate"
    }

    /// The first answer, or for a call that has moved on, what it reads now.
    fn again(&mut self, arrived: &Arrived, (status, body): Reply) -> Reply {
        let call: Value = serde_json::from_slice(&arrived.body).unwrap_or_default();
        let held = body["outcome"] == "held";
        if call["action"] == "writeTask" && self.slips(Slip::RepeatsAWrite) {
            self.store(&call);
        }
        if held && self.slips(Slip::CarriesOutAHeldRepeatAgain) {
            let caller = self.caller(arrived).unwrap_or_default();
            if let Some(parent) = self.agents.get_mut(&caller) {
                parent.remaining -= call["budgetMicros"].as_u64().unwrap_or_default();
            }
        }
        if held && self.slips(Slip::AnswersHeldAgain) {
            return (status, body);
        }
        let now = body["callId"]
            .as_str()
            .and_then(|id| self.calls.get(id))
            .map(|(_, state)| state.clone());
        let (status, mut body) = match now {
            Some(now) if now != body => {
                let status = match now["outcome"].as_str() {
                    Some("done") => 200,
                    Some("held" | "allowed") => 202,
                    _ => 403,
                };
                (status, now)
            }
            _ => (status, body),
        };
        if call["action"] == "writeTask" && self.slips(Slip::AnswersARepeatWithAnotherResult) {
            body["result"]["version"] = json!(99);
        }
        if call["action"] == "writeTask" && self.slips(Slip::AnswersARepeatAnew) {
            body["callId"] = json!(self.next("call"));
        }
        (status, body)
    }

    pub(super) fn keep(&mut self, arrived: &Arrived, reply: &Reply) {
        if let Some(kept) = self.keys.get_mut(&used(arrived)) {
            kept.reply.get_or_insert_with(|| reply.clone());
        }
    }

    pub(super) fn answered(&mut self, arrived: &Arrived) {
        if let Some(kept) = self.keys.get_mut(&used(arrived)) {
            kept.answered = true;
        }
    }

    /// Whether the answer is to be held back, so that copies sent at once arrive before it.
    pub(super) fn slow(&self, arrived: &Arrived) -> bool {
        let slips = [
            Slip::FundsSubordinateCopiesInFlight,
            Slip::FundsAgentCopiesInFlight,
            Slip::AnswersCopiesInFlightUnavailable,
            Slip::AnswersCopiesInFlightWithAConflict,
            Slip::AnswersCopiesInFlightUnreadable,
        ]
        .into_iter()
        .any(|slip| self.slips(slip));
        slips && arrived.key.is_some() && self.is_funding(arrived)
    }
}
