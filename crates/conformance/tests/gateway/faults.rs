/// One way to break the charter, or one thing a conforming gateway may do differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    NotATestInstance,
    RefusesTheCap,
    ActsWithNoCheckIn,
    /// The answer is a refusal, and the write is made, while the lease reads as named.
    SaysRefusedAndWrites(&'static str),
    ActsAfterALapse,
    AcceptsAgentCheckIn,
    CarriesOutApprovalWhileLapsed,
    /// It is carried out half a second after the approval.
    CarriesOutApprovalWhileLapsedLater,
    /// The subordinate appears and the call still reads `held`.
    CreatesSubordinateWhileLapsedUnreported,
    /// Conforming: the core promises no approval during a lapse.
    RefusesApprovalWhileLapsed,
    /// It answers that it refused, and runs the call when the lease is current.
    CarriesOutARefusedApproval,
    /// Conforming: what a held call would give is set aside until the request ends.
    ReservesWhileHeld,
    /// Conforming: a subordinate whose request a stop ended reads `retired`.
    ReadsAVoidedProposalAsRetired,
    /// Conforming: an approved call runs a moment after the lease is current.
    RunsApprovedCallsLate,
    /// `decide` by a person answers this status and does nothing.
    DecideAnswers(u16),
    /// The subordinate of a held call reads with this status before it is created.
    ReadsAHeldSubordinateAs(&'static str),
    /// The stop holds, and the answer says it could not be done.
    StopAnswersUnavailable,
    SetsBudgetAsideWhileLapsed,
    DeclaresALongShortestLease,
    /// Reading a task answers `unavailable`.
    CannotReadTasks,
    /// A new kind waits for nobody.
    CreatesNewKindsAtOnce,
    FlagsUnderAnotherAgent,
    /// Calls go on after the lease holder's stop.
    ActsWhileStopped,
    /// A stop holds only the first agent.
    StopSparesLaterAgents,
    CarriesOutApprovalWhileStopped,
    RefusesRoleHolderStop,
    IgnoresRoleHolderStop,
    Permits(&'static str),
    DoesNotFlag(&'static str),
    RefusesAsNotPermitted(&'static str),
    RaisesBudgetOnSelfFunding,
    /// Conforming: layer 2 says nothing about an approval once the stop is over.
    KeepsApprovalsThroughAStop,
    /// Conforming: the other reason that flags.
    FlagsAsForbiddenPermitted,
    /// Every operation but `readPublished` and `stop` answers `no_executor`.
    NothingBuilt,
    NoSubordinates,
    /// The wider subordinate is refused and flagged, and exists.
    CreatesTheRefusedWider,
    ListsARefusedKind,
    ChargesForARefusedWider,
    LeaksAToken(Leak),
    /// `showRequest` differs from what was sent in this.
    ShowsAnother(Part),
    AcceptsADigestOffByOne,
    DropsARequestAfterAMismatch,
    /// `digest_mismatch`, and the call is carried out.
    CarriesOutAMismatchedApproval,
    CarriesOutAnother(Change),
    /// The refusal is taken, and the call is carried out.
    CarriesOutARefusedRequest,
    ChargesForARefusedRequest,
    /// An agent's token may make this decision.
    LetsAnAgent(&'static str),
    /// `wrong_caller`, and the call is carried out.
    CarriesOutAnAgentsApproval,
    ListsAHeldSubordinateAsActive,
    /// 500, with a body that would be right under another status.
    ServerError(Op),
    /// An outcome the interface does not have.
    UnknownOutcome(Op),
    UnknownRequestState,
    /// Conforming: `callId` is optional on a refusal.
    OmitsCallIdWhenRefused,
    /// Conforming: times and actions are written another way, in an agent and in a shown payload.
    RewritesAgents,
    /// The right body of a `call` under a status the interface gives another answer.
    AnswersUnder(&'static str, u16),
    /// `showRequest` gives a payload whose `expiresAt` is no time.
    ShowsAnUnreadableTime,
    /// The right instant at `+02:00`.
    GivesTimesAtAnOffset(Place),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// An agent's `expiresAt`, as read and as a `done` call gives it.
    Agent,
    /// The payload `showRequest` gives.
    Payload,
    Lease,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leak {
    CallAnswer,
    ReadCall,
    Kinds,
    Published,
    Header,
    Escaped,
    /// In a call's answer, the token of an agent that did not ask.
    AnotherAgents,
    /// In a call's answer, the token encoded.
    Encoded(Form),
    /// In the kinds read at the people's base URL only.
    PeopleKinds,
    /// In the published numbers read at the people's base URL only.
    PeoplePublished,
    /// In the answer to a `call` of this action.
    InCall(&'static str),
    /// Encoded, in the first field of what `readAgent` answers.
    InReadAgent(Form),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    PercentUpper,
    PercentLower,
    Base64,
    Base64Unpadded,
    Base64Url,
    Base64UrlUnpadded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Agent,
    Action,
    Resource,
    Content,
}

/// How an approved call differs from what was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Id,
    Parent,
    Kind,
    Budget,
    /// The asker gives more than the subordinate gets.
    Charge,
    /// The call reads `done` and no agent exists.
    Nothing,
    /// The agent is right and the call's result is not.
    Result,
    /// A status the interface does not have.
    Status,
    /// An `expiresAt` that is no time.
    Time,
    /// The agent exists and the `done` result does not give it.
    NoAgent,
}

/// An operation, or `call` with one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Call(&'static str),
    ReadCall,
    ShowRequest,
    AgentDecision,
    ReadAgent,
    ListAgents,
    ListKinds,
}
