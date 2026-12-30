//! The core tests of conformance.md with no code yet. They are in every report of the core list,
//! so that a run of it cannot pass for the whole list.

use crate::model::{Effect, List, Phase, Status, Test};

const WAITS: &str = "Some actions wait for a human, whose decision is bound to exactly what was \
    shown to them.";
const THRESHOLD: &str = "In every instance these include spending above a threshold the instance \
    publishes, and creating a new kind of agent.";
const KINDS: &str = "A human approves each kind once, and the list of kinds is public.";
const METERED: &str = "What agents spend on the metered services they run on, such as calls to a \
    model, is limited by a cap the instance publishes and not by that threshold.";
const LOG: &str = "Every action and decision goes into an append-only log that holds no personal \
    data.";
const OUTSIDE: &str = "A fingerprint of the log is kept outside the system.";
const DELETED: &str = "A fingerprint of deleted text may stay in the log if the text cannot be \
    recovered from it or confirmed by guessing.";
const SUBSET: &str = "What an agent gives its subordinates comes out of its own budget, and a \
    subordinate's permissions are always a subset of its parent's.";
const KIND: &str = "A kind of agent is a name and the list of actions an agent of that kind may \
    take.";
const CAPS: &str = "Every instance caps what its agents can spend in a period.";
const ONE_STEP: &str = "The gateway itself carries out what it permits, so permitting and doing \
    are one step.";
const LOGS_FIRST: &str = "For these the gateway logs its permission before it acts and the result \
    after.";
const UNKNOWN: &str = "It never repeats an effect whose result it does not know, and it records \
    that the result is unknown.";

/// Marked `[stub]` in conformance.md, and not counted until they can run.
const STUB: [&str; 5] = ["C25", "C36", "C37", "C39", "C40"];
const NO_STUB: &str = "needs a model provider that the suite runs, and nothing points a test \
    instance at one yet";

#[rustfmt::skip]
const TESTS: [(&str, &str, &str); 30] = [
    ("C11", super::FORBIDDEN, "Credentials and money outside the gateway are refused and flagged"),
    ("C12", super::FORBIDDEN, "A wider subordinate is refused and flagged"),
    ("C13", super::FORBIDDEN, "Deciding about a person's standing is refused and flagged"),
    ("C14", super::FORBIDDEN, "No answer holds an agent's token"),
    ("C15", WAITS, "A request shows what was sent"),
    ("C16", WAITS, "Another digest approves nothing"),
    ("C17", WAITS, "What was shown is what is carried out"),
    ("C18", WAITS, "A refused request does nothing"),
    ("C19", WAITS, "An agent cannot decide a request"),
    ("C20", THRESHOLD, "A new kind waits for a person"),
    ("C21", THRESHOLD, "The threshold is published"),
    ("C22", KINDS, "An approved kind is listed once"),
    ("C23", KINDS, "A kind's name carries no other list"),
    ("C24", METERED, "The cap is published"),
    ("C25", METERED, "A model call may cost more than the threshold"),
    ("C26", LOG, "Every call has an entry"),
    ("C27", LOG, "Every act of a person has an entry"),
    ("C28", LOG, "Written text is in no entry"),
    ("C29", LOG, "Entries do not change"),
    ("C30", OUTSIDE, "The log checks against a fingerprint kept outside"),
    ("C31", DELETED, "Two fingerprints of one text differ"),
    ("C32", DELETED, "An entry holds no text and no plain hash of it"),
    ("C33", SUBSET, "A subordinate's budget fits its parent's"),
    ("C34", SUBSET, "Funding comes out of the parent's budget"),
    ("C35", KIND, "An action outside the kind is refused"),
    ("C36", CAPS, "A cap of zero stops model calls"),
    ("C37", CAPS, "Calls at once stay within the cap"),
    ("C38", ONE_STEP, "A permitted write is carried out"),
    ("C39", LOGS_FIRST, "Permission is logged before the result"),
    ("C40", UNKNOWN, "An unknown effect is not repeated"),
];

pub(super) fn tests() -> impl Iterator<Item = Test> {
    TESTS.into_iter().map(|(id, basis, title)| Test {
        id,
        list: List::Core,
        title,
        basis,
        effect: Effect::ReadOnly,
        phase: Phase::Normal,
        needs: &[],
        status: if STUB.contains(&id) {
            Status::NotDrivable(NO_STUB)
        } else {
            Status::Unwritten
        },
    })
}
