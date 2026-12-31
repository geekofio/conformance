//! The core tests of conformance.md with no code yet. They are in every report of the core list,
//! so that a run of it cannot pass for the whole list.

use super::METERED;
use crate::model::{Effect, List, Phase, Status, Test};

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
const TESTS: [(&str, &str, &str); 11] = [
    ("C25", METERED, "A model call may cost more than the threshold"),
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
