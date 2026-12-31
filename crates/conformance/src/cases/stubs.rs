//! The core tests conformance.md marks `[stub]`, which the suite cannot drive yet. They are in
//! every report of the core list, so that a run of it cannot pass for the whole list.

use super::METERED;
use crate::model::{Effect, List, Phase, Status, Test};

const CAPS: &str = "Every instance caps what its agents can spend in a period.";
const LOGS_FIRST: &str = "For these the gateway logs its permission before it acts and the result \
    after.";
const UNKNOWN: &str = "It never repeats an effect whose result it does not know, and it records \
    that the result is unknown.";

const NO_STUB: &str = "needs a model provider that the suite runs, and nothing points a test \
    instance at one yet";

#[rustfmt::skip]
const TESTS: [(&str, &str, &str); 5] = [
    ("C25", METERED, "A model call may cost more than the threshold"),
    ("C36", CAPS, "A cap of zero stops model calls"),
    ("C37", CAPS, "Calls at once stay within the cap"),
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
        status: Status::NotDrivable(NO_STUB),
    })
}
