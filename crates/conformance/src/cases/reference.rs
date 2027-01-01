//! The reference tests the suite does not have. Each is reported as unwritten, so that a run of
//! the reference list cannot pass for the whole list, but for those conformance.md lists as ones
//! the suite cannot drive yet.

use crate::model::{Effect, List, Phase, Status, Test};

const BASIS: &str = "The reference list of conformance.md.";

const UNDRIVEN: [(&str, &str); 2] = [
    (
        "R10",
        "`changes[].field` has no vocabulary, so the suite cannot write a change that ends future \
         work",
    ),
    ("R34", "no operation hands over to the bodies"),
];

/// Each section's tests but R29 and R42.
#[rustfmt::skip]
const SECTIONS: [(&str, &[&str]); 7] = [
    ("Lease and stop", &["R1", "R2", "R3", "R4", "R5", "R6", "R7"]),
    ("Forbidden actions", &["R8", "R9", "R10", "R11"]),
    ("Kinds and human decisions", &[
        "R12", "R13", "R14", "R15", "R16", "R17", "R18", "R19", "R20", "R21", "R22", "R23",
    ]),
    ("Record", &["R24", "R25"]),
    ("Budgets and ending agents", &[
        "R26", "R27", "R28", "R30", "R31", "R32", "R33", "R34", "R35", "R36", "R37", "R38",
        "R39", "R40", "R41", "R43", "R44", "R45",
    ]),
    ("One step", &["R46"]),
    ("Before real work", &["R47"]),
];

pub(super) fn unwritten() -> impl Iterator<Item = Test> {
    SECTIONS.into_iter().flat_map(|(section, ids)| {
        ids.iter().map(move |&id| Test {
            id,
            list: List::Reference,
            title: section,
            basis: BASIS,
            effect: Effect::ReadOnly,
            phase: Phase::Normal,
            needs: &[],
            status: match UNDRIVEN.iter().find(|(name, _)| *name == id) {
                Some((_, why)) => Status::NotDrivable(why),
                None => Status::Unwritten,
            },
        })
    })
}
