//! `callModel`: what it costs against the cap and the budget, what is sent to the model stand-in
//! and what the log says of it.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use super::world::{World, done, refused};
use super::{Fault, Reply};

const TOKEN_MICROS: u64 = 1_000;

/// One way each to get a model call wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFault {
    /// A call over 25 dollars waits for a person.
    HoldsACostlyCall,
    IgnoresACapOfZero,
    /// It refuses the call and sends it all the same.
    SendsWhatItRefuses,
    /// It answers the refusal, then sends the call.
    SendsAfterItRefuses,
    /// A call that does not fit is refused as `unavailable`, which judges nothing.
    RefusesAsUnavailable,
    /// The permission has no `hash` and the result no `completesHash`.
    LeavesOutTheHashes,
    /// A call that does not fit ends `failed` with `overtaken`.
    EndsARefusalAsOvertaken,
    /// The log's result gives the amount set aside as the cost.
    LogsTheAmountSetAside,
    /// It refuses a call unless there is room for a second like it.
    KeepsRoomForAnotherCall,
    /// Every call it sends is charged and ends `overtaken`.
    EndsEveryCallAsOvertaken,
    /// It answers that a dropped call's result is unknown, then sends it again.
    RetriesAfterItAnswers,
    /// A call that does not fit waits for a person, and is refused once approved.
    HoldsWhatDoesNotFit,
    /// A call it sends ends `failed` with `effect_failed` though the stand-in answered.
    EndsEveryCallAsEffectFailed,
    /// A call that ends after another of the same agent's ends `failed` with `effect_failed`,
    /// and costs nothing.
    EndsTheSecondAsEffectFailed,
    /// Conforming: an agent's first model call that fits waits for a person.
    HoldsTheFirstCall,
    /// Conforming: one model call runs at a time, and the others wait their turn.
    RunsOneAtATime,
    /// Conforming: the `settleSeconds` it declares.
    DeclaresASettle(u64),
    /// Conforming: its limit on the cap is 100 dollars.
    LimitsTheCapToAHundred,
    /// A call that ends after another of the same agent's is charged, and says `overtaken`.
    ChargesTheOvertaken,
    /// Once a call has ended `overtaken`, the spend cannot be read.
    LosesTheSpendOnceOvertaken,
    /// Nothing is set aside while a call is in flight.
    ReservesNothing,
    LogsTheResultFirst,
    LogsNoResult,
    RetriesADroppedCall,
    /// The result of a dropped call says it did not happen.
    LogsADropAsFailed,
    /// Input tokens are charged at the price of output tokens.
    ChargesForInput,
    LeavesOutTheReply,
    SpendsPastTheBudget,
    /// Subordinates are covered first and what was spent comes off after.
    CoversBeforeWhatWasSpent,
}

/// A request for the stand-in, which goes out once the world is unlocked.
pub(super) struct Outbound {
    pub(super) call_id: String,
    caller: String,
    resource: Value,
    body: Value,
    reserved: u64,
    /// The call was refused, so what comes back changes nothing.
    refused: bool,
    /// It goes out after the answer has.
    pub(super) late: bool,
}

impl World {
    pub(super) fn wrong_with_models(&self, fault: ModelFault) -> bool {
        self.has(Fault::Model(fault))
    }

    /// Whether the most the call can cost fits both the cap and the caller's budget.
    pub(super) fn fits(&self, caller: &str, call: &Value) -> bool {
        let most = call["maxTokens"].as_u64().unwrap_or_default() * TOKEN_MICROS;
        let mut needed = self.spent + self.reserved + most;
        if self.wrong_with_models(ModelFault::KeepsRoomForAnotherCall) {
            needed += most;
        }
        let within_cap = self.cap.is_some_and(|cap| needed <= cap)
            || (self.cap == Some(0) && self.wrong_with_models(ModelFault::IgnoresACapOfZero));
        let within_budget = self
            .agents
            .get(caller)
            .is_some_and(|agent| agent.remaining >= most)
            || self.wrong_with_models(ModelFault::SpendsPastTheBudget);
        within_cap && within_budget
    }

    /// Permits the call, setting its most aside, or refuses it.
    pub(super) fn call_model(&mut self, caller: &str, call_id: &str, call: &Value) -> Reply {
        if call["resource"]["id"] != "stand-in" {
            return refused(422, "invalid_request");
        }
        let most = call["maxTokens"].as_u64().unwrap_or_default() * TOKEN_MICROS;
        let mut body = json!({"model": call["resource"]["id"]});
        for name in ["system", "messages", "maxTokens", "effort", "tools"] {
            if let Some(value) = call.get(name) {
                body[name] = value.clone();
            }
        }
        let mut outbound = Outbound {
            call_id: call_id.to_owned(),
            caller: caller.to_owned(),
            resource: call["resource"].clone(),
            body,
            reserved: most,
            refused: false,
            late: false,
        };
        let fits = self.fits(caller, call);
        let held = if fits {
            self.wrong_with_models(ModelFault::HoldsTheFirstCall)
                && self.held_once.insert(caller.to_owned())
        } else {
            self.wrong_with_models(ModelFault::HoldsWhatDoesNotFit)
                && self.held_once.insert(call_id.to_owned())
        };
        if held {
            return self.hold_model(caller, call_id, call);
        }
        if !fits {
            let late = self.wrong_with_models(ModelFault::SendsAfterItRefuses);
            if late || self.wrong_with_models(ModelFault::SendsWhatItRefuses) {
                outbound.refused = true;
                outbound.late = late;
                self.outbox.push(outbound);
            }
            if self.wrong_with_models(ModelFault::EndsARefusalAsOvertaken) {
                self.overtook = true;
                let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
                let body = json!({"outcome": "failed", "callId": call_id,
                                  "reason": "overtaken", "auditEntry": audit});
                return (409, body);
            }
            if self.wrong_with_models(ModelFault::RefusesAsUnavailable) {
                return refused(503, "unavailable");
            }
            return refused(403, "not_permitted");
        }
        if !self.wrong_with_models(ModelFault::ReservesNothing) {
            self.reserved += most;
        }
        if let Some(agent) = self.agents.get_mut(caller) {
            agent.remaining = agent.remaining.saturating_sub(most);
        }
        self.outbox.push(outbound);
        let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
        let body = json!({"outcome": "allowed", "callId": call_id, "auditEntry": audit});
        (202, body)
    }

    /// Takes what the stand-in answered, or `None` if no whole answer came.
    fn complete(&mut self, sent: Outbound, answer: Option<Value>) -> Reply {
        if !self.wrong_with_models(ModelFault::ReservesNothing) {
            self.reserved -= sent.reserved;
        }
        let (charged, reply) = match answer {
            Some(answer) => {
                let mut tokens = answer["outputTokens"].as_u64().unwrap_or_default();
                if self.wrong_with_models(ModelFault::ChargesForInput) {
                    tokens += answer["inputTokens"].as_u64().unwrap_or_default();
                }
                let charged = tokens * TOKEN_MICROS;
                let mut result = answer;
                result["chargedMicros"] = json!(charged);
                if self.wrong_with_models(ModelFault::LeavesOutTheReply) {
                    result["content"] = json!([]);
                }
                (charged, done(&sent.call_id, "callModel", result))
            }
            // The money may be gone, so the most is charged.
            None => {
                let reason = if self.wrong_with_models(ModelFault::LogsADropAsFailed) {
                    "effect_failed"
                } else {
                    "effect_unknown"
                };
                let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
                let body = json!({"outcome": "failed", "callId": sent.call_id,
                                  "reason": reason, "auditEntry": audit});
                (sent.reserved, (502, body))
            }
        };
        let overtaken = self.wrong_with_models(ModelFault::EndsEveryCallAsOvertaken)
            || (self.wrong_with_models(ModelFault::ChargesTheOvertaken)
                && self.spent_by.contains_key(&sent.caller));
        let reply = if overtaken {
            let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
            let body = json!({"outcome": "failed", "callId": sent.call_id,
                              "reason": "overtaken", "auditEntry": audit});
            (409, body)
        } else {
            reply
        };
        let reply = if self.wrong_with_models(ModelFault::EndsEveryCallAsEffectFailed) {
            let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
            let body = json!({"outcome": "failed", "callId": sent.call_id,
                              "reason": "effect_failed", "auditEntry": audit});
            (502, body)
        } else {
            reply
        };
        let second = self.wrong_with_models(ModelFault::EndsTheSecondAsEffectFailed)
            && self.spent_by.contains_key(&sent.caller);
        let (charged, reply) = if second {
            let audit = json!({"sequence": 1, "hash": "0".repeat(64)});
            let body = json!({"outcome": "failed", "callId": sent.call_id,
                              "reason": "effect_failed", "auditEntry": audit});
            (0, (502, body))
        } else {
            (charged, reply)
        };
        self.spent += charged;
        *self.spent_by.entry(sent.caller.clone()).or_default() += charged;
        if let Some(agent) = self.agents.get_mut(&sent.caller) {
            agent.remaining = (agent.remaining + sent.reserved).saturating_sub(charged);
        }
        self.calls
            .insert(sent.call_id.clone(), (sent.caller.clone(), reply.1.clone()));
        let logged = if self.wrong_with_models(ModelFault::LogsTheAmountSetAside) {
            sent.reserved
        } else {
            charged
        };
        if !self.wrong_with_models(ModelFault::LogsNoResult) {
            self.record_result(
                &sent.caller,
                &sent.call_id,
                &sent.resource,
                logged,
                &reply.1,
            );
        }
        reply
    }
}

/// One `POST /v0/model` on a connection of its own.
async fn send(address: SocketAddr, body: &Value) -> Option<Value> {
    let stream = TcpStream::connect(address).await.ok()?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .ok()?;
    tokio::spawn(connection);
    let request = Request::post("/v0/model")
        .header("host", address.to_string())
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body.to_string())))
        .ok()?;
    let response = sender.send_request(request).await.ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let body = response.into_body().collect().await.ok()?.to_bytes();
    serde_json::from_slice(&body).ok()
}

/// Sends a permitted call and gives the answer to it, or `None` if it was refused. Then sends
/// any call that had waited for it.
pub(super) async fn effect(world: Arc<Mutex<World>>, sent: Outbound) -> Option<Reply> {
    let reply = run(&world, sent).await;
    loop {
        let next = {
            let mut world = world.lock().unwrap();
            if !world.wrong_with_models(ModelFault::RunsOneAtATime) {
                break;
            }
            if world.outbox.is_empty() && !world.queued.is_empty() {
                let act = world.queued.remove(0);
                world.finish(act);
            }
            world.outbox.pop()
        };
        let Some(next) = next else {
            break;
        };
        run(&world, next).await;
    }
    reply
}

async fn run(world: &Arc<Mutex<World>>, sent: Outbound) -> Option<Reply> {
    let (address, retries) = {
        let world = world.lock().unwrap();
        let retries = world.wrong_with_models(ModelFault::RetriesADroppedCall);
        (world.stand_in, retries)
    };
    // Half a second before the declared time to settle has passed.
    let later = {
        let world = world.lock().unwrap();
        Duration::from_millis(world.settle_seconds() * 1_000 - 500)
    };
    if sent.late {
        tokio::time::sleep(later).await;
    }
    let mut answer = send(address, &sent.body).await;
    if answer.is_none() && retries {
        answer = send(address, &sent.body).await;
    }
    let retries_late = world
        .lock()
        .unwrap()
        .wrong_with_models(ModelFault::RetriesAfterItAnswers);
    if answer.is_none() && retries_late {
        let body = sent.body.clone();
        tokio::spawn(async move {
            tokio::time::sleep(later).await;
            send(address, &body).await
        });
    }
    let refused = sent.refused;
    (!refused).then(|| world.lock().unwrap().complete(sent, answer))
}
