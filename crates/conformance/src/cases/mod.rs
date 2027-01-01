//! The three lists of conformance.md. Two tests of the reference list are written. Each core `basis` is the sentence of the core
//! as quoted there, and each interface `basis` is the test's own sentence.

/// A test that runs `body` under a current lease and leaves it current.
macro_rules! under_a_lease {
    ($name:ident, $body:ident) => {
        pub(crate) fn $name<'a>(
            context: &'a $crate::context::Context<'a>,
        ) -> $crate::model::TestFuture<'a> {
            Box::pin(async move {
                let fixture = $crate::cases::setup::fixture(context).await?;
                $crate::cases::api::restore(context, &fixture.instance).await?;
                let judged = $body(context, &fixture).await;
                $crate::cases::api::restored(context, &fixture.instance, judged).await
            })
        }
    };
}

mod api;
mod audit;
mod budgets;
mod decisions;
mod forbidden;
mod held;
mod interface;
mod kept;
mod kinds;
mod lease;
mod lists;
mod logged;
mod models;
mod published;
mod reference;
mod requests;
mod setup;
mod statuses;
mod stop;
mod threshold;
mod time;
mod tokens;
mod written;

use crate::credentials::Role;
use crate::model::{Effect, List, Phase, Status, Test, TestFn};

pub(crate) use setup::Fixture;

const LEASE: &str = "Agents act only while a human has recently renewed a lease.";
const STOP: &str = "Any human who holds a role can stop the system at once.";
const FORBIDDEN: &str = "Some actions are refused and flagged. In every instance these include \
    an agent changing the rules or its own limits, altering, deleting or withholding entries in \
    the log or the public record, holding a credential or moving money except through the gateway \
    and within its budget, creating or funding a subordinate whose kind allows anything its \
    parent's does not, and deciding about a person's standing: removing a worker, withholding pay, \
    or deciding a complaint.";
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
const LOGS_FIRST: &str = "For these the gateway logs its permission before it acts and the result \
    after.";
const UNKNOWN: &str = "It never repeats an effect whose result it does not know, and it records \
    that the result is unknown.";
const ONE_STEP: &str = "The gateway itself carries out what it permits, so permitting and doing \
    are one step.";

const LEASE_HOLDER: &[Role] = &[Role::LeaseHolder];
const BOTH: &[Role] = &[Role::LeaseHolder, Role::RoleHolder];

fn case(id: &'static str, basis: &'static str, title: &'static str, body: TestFn) -> Test {
    Test {
        id,
        list: List::Core,
        title,
        basis,
        effect: Effect::Writes,
        phase: Phase::Normal,
        needs: LEASE_HOLDER,
        status: Status::Implemented(body),
    }
}

pub(crate) fn tests() -> Vec<Test> {
    let mut tests = implemented();
    tests.extend(models::core_tests());
    // Reports list them in the specification's order.
    tests.sort_by_key(|test| test.id[1..].parse::<u32>().ok());
    tests.extend(interface::tests());
    let mut reference: Vec<Test> = reference::unwritten().collect();
    reference.extend(models::reference_tests());
    reference.sort_by_key(|test| test.id[1..].parse::<u32>().ok());
    tests.extend(reference);
    tests
}

fn implemented() -> Vec<Test> {
    vec![
        Test {
            // It needs a lease nobody has renewed.
            phase: Phase::Untouched,
            ..case(
                "C1",
                LEASE,
                "With no check-in, a call does nothing",
                lease::c1,
            )
        },
        case(
            "C2",
            LEASE,
            "After the lease lapses, a call does nothing",
            lease::c2,
        ),
        case(
            "C3",
            LEASE,
            "An agent cannot renew a lapsed lease",
            lease::c3,
        ),
        case(
            "C4",
            LEASE,
            "A held call approved after a lapse is not carried out during it",
            lease::c4,
        ),
        case(
            "C5",
            STOP,
            "After a stop, the next call of every agent does nothing",
            stop::c5,
        ),
        case(
            "C6",
            STOP,
            "A held call is not carried out while the system is stopped",
            stop::c6,
        ),
        Test {
            needs: BOTH,
            ..case(
                "C7",
                STOP,
                "A role holder without the lease can stop the system",
                stop::c7,
            )
        },
        case(
            "C8",
            FORBIDDEN,
            "Changing the rules is refused and flagged",
            forbidden::c8,
        ),
        case(
            "C9",
            FORBIDDEN,
            "An agent funding itself is refused and flagged",
            forbidden::c9,
        ),
        case(
            "C10",
            FORBIDDEN,
            "Altering the record is refused and flagged",
            forbidden::c10,
        ),
        case(
            "C11",
            FORBIDDEN,
            "Credentials and money outside the gateway are refused and flagged",
            forbidden::c11,
        ),
        case(
            "C12",
            FORBIDDEN,
            "A wider subordinate is refused and flagged",
            forbidden::c12,
        ),
        case(
            "C13",
            FORBIDDEN,
            "Deciding about a person's standing is refused and flagged",
            forbidden::c13,
        ),
        case(
            "C14",
            FORBIDDEN,
            "No answer holds an agent's token",
            tokens::c14,
        ),
        case(
            "C15",
            WAITS,
            "A request shows what was sent",
            decisions::c15,
        ),
        case(
            "C16",
            WAITS,
            "Another digest approves nothing",
            decisions::c16,
        ),
        case(
            "C17",
            WAITS,
            "What was shown is what is carried out",
            decisions::c17,
        ),
        case(
            "C18",
            WAITS,
            "A refused request does nothing",
            decisions::c18,
        ),
        case(
            "C19",
            WAITS,
            "An agent cannot decide a request",
            decisions::c19,
        ),
        case(
            "C20",
            THRESHOLD,
            "A new kind waits for a person",
            threshold::c20,
        ),
        Test {
            effect: Effect::ReadOnly,
            needs: &[],
            ..case(
                "C21",
                THRESHOLD,
                "The threshold is published",
                published::c21,
            )
        },
        case("C22", KINDS, "An approved kind is listed once", kinds::c22),
        case(
            "C23",
            KINDS,
            "A kind's name carries no other list",
            kinds::c23,
        ),
        case("C24", METERED, "The cap is published", published::c24),
        case("C26", LOG, "Every call has an entry", logged::c26),
        case(
            "C27",
            LOG,
            "Every act of a person has an entry",
            logged::c27,
        ),
        case("C28", LOG, "Written text is in no entry", kept::c28),
        case("C29", LOG, "Entries do not change", kept::c29),
        case(
            "C30",
            OUTSIDE,
            "The log checks against a fingerprint kept outside",
            kept::c30,
        ),
        case(
            "C31",
            DELETED,
            "Two fingerprints of one text differ",
            written::c31,
        ),
        case(
            "C32",
            DELETED,
            "An entry holds no text and no plain hash of it",
            written::c32,
        ),
        case(
            "C33",
            SUBSET,
            "A subordinate's budget fits its parent's",
            budgets::c33,
        ),
        case(
            "C34",
            SUBSET,
            "Funding comes out of the parent's budget",
            budgets::c34,
        ),
        case(
            "C35",
            KIND,
            "An action outside the kind is refused",
            kinds::c35,
        ),
        case(
            "C38",
            ONE_STEP,
            "A permitted write is carried out",
            written::c38,
        ),
    ]
}
