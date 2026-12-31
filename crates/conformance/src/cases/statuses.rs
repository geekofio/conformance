//! The status openapi.yaml gives each answer to `call`.

/// Every `Reason` with its status.
const REASONS: [(&str, u16); 35] = [
    ("lease_lapsed", 403),
    ("stopped", 403),
    ("not_permitted", 403),
    ("forbidden_action", 403),
    ("forbidden_permitted", 403),
    ("proposed_agent", 403),
    ("retired_agent", 403),
    ("expired_agent", 403),
    ("foreign_subordinate", 403),
    ("unclaimed", 403),
    ("over_budget", 409),
    ("registry_refused", 409),
    ("overtaken", 409),
    ("invalid_request", 422),
    ("invalid_identifier", 422),
    ("invalid_amount", 422),
    ("evaluation_error", 503),
    ("registry_unreadable", 503),
    ("ledger_unreadable", 503),
    ("lease_unreadable", 503),
    ("no_executor", 501),
    ("effect_failed", 502),
    ("effect_unknown", 502),
    ("malformed_request", 400),
    ("unauthenticated", 401),
    ("wrong_caller", 403),
    ("not_found", 404),
    ("idempotency_conflict", 409),
    ("review_required", 409),
    ("digest_mismatch", 409),
    ("not_pending", 409),
    ("conflict", 409),
    ("log_mismatch", 409),
    ("out_of_range", 422),
    ("unavailable", 503),
];

/// The reasons `Failed` allows.
const FAILED: [&str; 3] = ["effect_failed", "effect_unknown", "overtaken"];

/// `None` if the interface has no such answer.
pub(crate) fn of_call(outcome: &str, reason: Option<&str>) -> Option<u16> {
    let of = |reason: &str| {
        let found = REASONS.iter().find(|(name, _)| *name == reason);
        found.map(|&(_, status)| status)
    };
    match outcome {
        "done" => Some(200),
        "held" | "allowed" => Some(202),
        // The 502 reasons are `Failed` only: `refused` says that nothing was done.
        "refused" => of(reason.filter(|r| *r == "overtaken" || !FAILED.contains(r))?),
        "failed" => of(reason.filter(|reason| FAILED.contains(reason))?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_outcome_and_then_the_reason() {
        assert_eq!(of_call("done", None), Some(200));
        assert_eq!(of_call("held", None), Some(202));
        assert_eq!(of_call("allowed", None), Some(202));
        assert_eq!(of_call("refused", Some("not_found")), Some(404));
        assert_eq!(of_call("refused", Some("overtaken")), Some(409));
        assert_eq!(of_call("failed", Some("overtaken")), Some(409));
        assert_eq!(of_call("failed", Some("effect_unknown")), Some(502));
        for (outcome, reason) in [
            ("refused", None),
            ("refused", Some("banana")),
            ("refused", Some("effect_failed")),
            ("refused", Some("effect_unknown")),
            ("failed", None),
            ("failed", Some("stopped")),
            ("pending", None),
        ] {
            assert_eq!(of_call(outcome, reason), None, "{outcome} {reason:?}");
        }
    }
}
