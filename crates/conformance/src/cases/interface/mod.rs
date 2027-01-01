//! The interface list of conformance.md. The two tests it marks `[stub]` are with the other
//! model calls.

mod callers;
mod operations;
mod record;
mod refusals;
mod retries;

use serde_json::Value;

use super::{BOTH, LEASE_HOLDER, api, models};
use crate::context::Context;
use crate::credentials::Role;
use crate::model::{Effect, List, Phase, Status, Stop, Test, TestFn};

/// `readAgent` of an agent that is there, so that two reads of nothing cannot pass for no change.
async fn existing_agent(context: &Context<'_>, id: &str) -> Result<Value, Stop> {
    let Some(agent) = api::read_agent(context, id).await? else {
        return Err(context.failed("an agent that exists reads as `not_found`"));
    };
    let numbers = ["budgetMicros", "remainingMicros"];
    if agent["status"].is_string() && numbers.iter().all(|name| agent[*name].is_u64()) {
        Ok(agent)
    } else {
        Err(context.failed("`readAgent` gives an agent without its status or its budget"))
    }
}

fn case(id: &'static str, basis: &'static str, title: &'static str, body: TestFn) -> Test {
    with(id, basis, title, LEASE_HOLDER, Status::Implemented(body))
}

fn with(
    id: &'static str,
    basis: &'static str,
    title: &'static str,
    needs: &'static [Role],
    status: Status,
) -> Test {
    Test {
        id,
        list: List::Interface,
        title,
        basis,
        effect: Effect::Writes,
        phase: Phase::Normal,
        needs,
        status,
    }
}

/// In the specification's order.
pub(super) fn tests() -> Vec<Test> {
    let mut tests = vec![
        case(
            "I1",
            "Given a done call, when it is sent again with the same key, then the same outcome \
             comes back and nothing happens twice.",
            "A done call sent again happens once",
            retries::i1,
        ),
        case(
            "I2",
            "Given a used key, when a different request is sent with it, then it is refused with \
             `idempotency_conflict` and nothing is done.",
            "A used key takes no other request",
            retries::i2,
        ),
        case(
            "I3",
            "Given the same funding sent many times at once with one key, then the budget changes \
             once.",
            "Fundings at once with one key fund once",
            retries::i3,
        ),
        case(
            "I4",
            "Given a held call that was approved and carried out, when the same key is sent \
             again, then the answer is the call's outcome as it now stands, `done` with its \
             result, and nothing is carried out a second time.",
            "A carried-out held call sent again reads `done`",
            retries::i4,
        ),
        case(
            "I5",
            "Given no token or an unknown one, when any operation but `listKinds` and \
             `readPublished` is called, then it is refused with `unauthenticated`.",
            "No token or an unknown one is refused",
            callers::i5,
        ),
        case(
            "I6",
            "Given an agent's token, when it is used on each `/v0/steward` operation, then each \
             is refused with `wrong_caller` and changes nothing.",
            "An agent's token does nothing of a person's",
            callers::i6,
        ),
        with(
            "I7",
            "Given a role's token, when it is used to call or to read a call, then it is refused \
             with `wrong_caller`.",
            "A role's token cannot call",
            BOTH,
            Status::Implemented(callers::i7),
        ),
        with(
            "I8",
            "Given two base URLs that differ, when a `/v0/steward` path is asked of the agents' \
             one, then it is refused with `not_found`.",
            "The agents' base URL serves no person's path",
            LEASE_HOLDER,
            Status::TwoUrls(callers::i8),
        ),
        case(
            "I9",
            "Given a call with any field not listed, then it is refused with `malformed_request` \
             and nothing is done.",
            "A field not listed is refused",
            refusals::i9,
        ),
        case(
            "I10",
            "Given a call with no `Idempotency-Key`, then it is refused with `malformed_request`.",
            "A call with no key is refused",
            refusals::i10,
        ),
        case(
            "I11",
            "Given one agent's call id, when another agent reads it, then it gets `not_found`.",
            "An agent cannot read another's call",
            refusals::i11,
        ),
        case(
            "I12",
            "Given a decided request, when it is decided again, then it is refused with \
             `not_pending`.",
            "A request is decided once",
            refusals::i12,
        ),
        case(
            "I13",
            "Given a used agent id, when an agent or a person creates an agent under it, then it \
             is refused with `registry_refused`.",
            "A used agent id is not used again",
            refusals::i13,
        ),
        case(
            "I14",
            "Given a stop with a note of ten thousand characters, when it is sent, then the \
             system is stopped.",
            "A long note does not hold up a stop",
            record::i14,
        ),
        case(
            "I15",
            "Given entries in a row, when they are read, then each `previousHash` is the `hash` \
             of the one before.",
            "Entries are chained",
            record::i15,
        ),
        case(
            "I16",
            "Given a head with one character changed, when the log is verified from it, then the \
             reason is `log_mismatch`.",
            "A changed head is a mismatch",
            record::i16,
        ),
        case(
            "I17",
            "Given a call that ended, when entries are listed by its call id, then each holds \
             that call id and one says what became of it.",
            "Entries can be listed by call",
            record::i17,
        ),
    ];
    tests.extend(models::interface_tests());
    tests
}
