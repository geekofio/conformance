//! One way each to break what the interface list checks.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slip {
    /// A write sent again under its key is made again.
    RepeatsAWrite,
    /// It is answered with a `callId` of its own.
    AnswersARepeatAnew,
    /// A different request under a used key is carried out.
    TakesAnotherRequestUnderAKey,
    /// It gets the first request's answer.
    AnswersAUsedKeyAsTheFirst,
    /// Copies of a subordinate's funding that arrive while the first is unanswered are each
    /// carried out.
    FundsSubordinateCopiesInFlight,
    /// The same of a top-level agent's.
    FundsAgentCopiesInFlight,
    /// Conforming: a copy of a funding that arrives while the first is unanswered is told
    /// `unavailable`.
    AnswersCopiesInFlightUnavailable,
    AnswersCopiesInFlightWithAConflict,
    /// Every copy of a subordinate's funding is a call of its own.
    FilesACallForEachCopy,
    AnswersARepeatWithAnotherResult,
    /// A held call sent again still reads `held`.
    AnswersHeldAgain,
    /// It reads `done`, and the parent pays again.
    CarriesOutAHeldRepeatAgain,
    /// This read by a person takes no token.
    TakesNoTokenOn(&'static str),
    CallsAnUnknownTokenWrongCaller,
    ReadsACallWithNoToken,
    /// An agent's token may use this path.
    LetsAnAgentOn(&'static str),
    /// `wrong_caller`, and what was asked at this path is done.
    ActsThenRefusesAnAgent(&'static str),
    /// `wrong_caller`, and the log says the act was done.
    LogsAnActItRefusedAnAgent,
    /// `wrong_caller`, and the request the agent decided waits no more.
    EndsTheRequestForAnAgent,
    /// `readSpendingCap` gives no `capMicros`.
    OmitsTheCap,
    /// The log gives a held call's id to the decision on it and not to its result.
    LosesTheResultsCallId,
    CallsARoleUnauthenticated,
    ServesStewardToAgents,
    IgnoresUnlistedFields,
    TakesACallWithNoKey,
    ShowsAnyAgentsCall,
    DecidesTwice,
    CallsASecondDecisionAConflict,
    ReusesASubordinatesId,
    ReusesARootAgentsId,
    RefusesALongNote,
    /// It answers 200 and does not stop.
    IgnoresALongNote,
    /// A listed entry's `previousHash` is not the one before's `hash`.
    BreaksTheChain,
    IgnoresTheCallIdFilter,
    /// The entries of one call leave out what became of it.
    LeavesTheOutcomeOutByCall,
}
