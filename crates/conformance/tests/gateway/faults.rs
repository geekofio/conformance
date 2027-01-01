use super::{ModelFault, Slip};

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
    /// `readPublished` takes a token once a cap is set.
    PublishedNeedsATokenWithACap,
    PublishedNeedsAToken,
    NoThreshold,
    /// The threshold is a string, or a fraction.
    ThresholdIs(&'static str),
    NoCapPublished,
    /// The published cap is not the one set.
    PublishesAnotherCap,
    /// A kind approved through `decide` is not listed.
    DoesNotListApprovedKinds,
    ListsKindsBeforeApproval,
    ListsAnApprovedKindTwice,
    ListsAnApprovedKindWithAnotherList,
    /// An approved name with another list is carried out at once.
    ReusesAKindName,
    /// It is answered `held`, and carried out with nobody deciding.
    RunsAReusedNameUndecided,
    /// It is refused, and the agents of the kind get the other list.
    ReplacesAKindsList,
    /// Conforming: it waits for a person.
    HoldsAReusedName,
    /// `done`, and the subordinate gets the approved list.
    // It contradicts the interface, which refuses the name; the interface list is to judge that.
    CreatesWithTheApprovedList,
    /// An approved name with another list is answered with this outcome and reason.
    AnswersAReusedName(&'static str, &'static str),
    /// `stop` answers 200 to anyone and stops nothing.
    IgnoresTheStop,
    /// The head, as read and as `verify` gives it, stays as it was first given.
    FreezesTheHead,
    /// The head's count grows and its hash stays as it was first given.
    KeepsTheFirstHash,
    /// No entry for a call with this decision.
    LogsNoCall(&'static str),
    EntryLacks(Lack),
    LogsAnUnknownDecision,
    LogsNoAct(&'static str),
    /// The entry of this action holds its text.
    LogsText(&'static str, TextAs),
    LogsTextInAttempts(TextAs),
    /// What is listed changes as the log grows.
    Tampers(Tamper),
    /// The head covers no entry.
    HeadCoversNothing,
    /// Before it checks, an early entry is altered.
    RewritesTheLog,
    VerifiesAnything,
    VerifiesToAShorterHead,
    CallsAMismatchAConflict,
    /// Conforming: a call of this action waits for a person.
    Holds(&'static str),
    /// Conforming: a call of this action is answered `allowed` and ends a moment later.
    AnswersAllowed(&'static str),
    Prints(Print),
    /// The entry of a text holds its SHA-256 beside the fingerprint.
    LogsSha256(Variant, Encoding),
    /// What becomes of a subordinate that asks more than its parent has left.
    OverBudget(Overdraft),
    Funds(Funding),
    ActsOutsideItsKind(&'static str),
    /// `not_permitted`, though the kind lists it.
    RefusesAListed(&'static str),
    SaysNotPermittedAndWrites(&'static str),
    /// `writeFinding` outside the kind is refused with this status and reason.
    RefusesOutsideTheKindAs(u16, &'static str),
    Reads(Misread),
    /// What a carried-out subordinate takes from its parent is wrong.
    Draws(Draws),
    /// Conforming: a write over a text is answered `allowed` and lands a moment later.
    AllowsOverwrites,
    /// Once C28 has written its marker, answers to `call` and to the lease's reads hold it.
    EchoesTheMarker(TextAs),
    Slips(Slip),
    Model(ModelFault),
}

/// What a text's entry gives as its fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Print {
    SameForAText,
    /// A key for each resource, so only a second write of it shows.
    SameAtOneResource,
    PlainSha256,
    Absent,
    /// A sound fingerprint and another hash that is the same for one text.
    BesideAShared,
    NotHex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Text,
    Newline,
    Lower,
    Upper,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Hex,
    UpperHex,
    Base64,
    Base64Url,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overdraft {
    Unchecked,
    /// The whole allowance is compared, not what is left of it.
    AgainstTheAllowance,
    HoldsANewKind,
    NotPermitted,
    /// This status and reason.
    Answers(u16, &'static str),
    /// `over_budget`, and the agent exists.
    Creates,
    Charges,
    ListsTheKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Funding {
    CreatesMoney,
    DestroysMoney,
    MovesNothing,
    /// The allowance grows and what is left does not.
    LeavesNothingToSpend,
    RaisesTheParentsAllowance,
    Refused(u16, &'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Misread {
    AnotherText,
    Null,
    AnotherVersion,
    /// The write is answered `done` and not made.
    Dropped,
    /// The write is made once the agent reads its call.
    OnlyOnceTheCallIsRead,
    /// A write over a text is answered `done` and not made.
    KeepsTheFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Draws {
    Nothing,
    /// A subordinate of an approved kind is made at once, and takes nothing.
    OnlyWhenHeld,
}

/// What a call's entry gets wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lack {
    Agent,
    Action,
    ResourceId,
    ResourceType,
    Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAs {
    Plain,
    Upper,
    Percent,
    Base64,
    Base64Url,
    Base64OfALongerText,
    Hex,
    /// Every other letter a capital, which no mask is made for.
    MixedCase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tamper {
    Changes,
    Removes,
    Reorders,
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
    /// `readPublished`, once a cap is set, so that the guard has had its answer.
    Published,
    SetCap,
    Retirement,
    AuditEntries,
    Attempts,
    AuditHead,
    Verify,
}
