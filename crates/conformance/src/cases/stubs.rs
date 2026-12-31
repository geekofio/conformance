//! The core and interface tests conformance.md marks `[stub]`, which the suite cannot drive
//! yet. They are in every report of their list, so that a run cannot pass for the whole list.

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

#[rustfmt::skip]
const INTERFACE: [(&str, &str, &str); 2] = [
    ("I18", "Given a model call, when its entries are read, then the result entry holds the exact \
        cost.", "The result entry holds the exact cost"),
    ("I19", "Given a model call, when it is answered, then the reply is in the answer.",
        "The reply is in the answer"),
];

pub(super) fn tests() -> impl Iterator<Item = Test> {
    undriven(List::Core, TESTS)
}

pub(super) fn interface_tests() -> impl Iterator<Item = Test> {
    undriven(List::Interface, INTERFACE)
}

fn undriven<const N: usize>(
    list: List,
    tests: [(&'static str, &'static str, &'static str); N],
) -> impl Iterator<Item = Test> {
    tests.into_iter().map(move |(id, basis, title)| Test {
        id,
        list,
        title,
        basis,
        effect: Effect::ReadOnly,
        phase: Phase::Normal,
        needs: &[],
        status: Status::NotDrivable(NO_STUB),
    })
}
