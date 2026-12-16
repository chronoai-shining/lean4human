#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// A public snapshot becomes visible after its bytes change or its source recovers.
#[cfg_attr(verus_keep_ghost, verus_spec(send => ensures send == (!same_payload || unavailable)))]
pub fn publish_live_frame(same_payload: bool, unavailable: bool) -> bool {
    !same_payload || unavailable
}

/// A receipt notification can only describe the complete suffix of this generation.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (sequence <= 9007199254740991 && valid_ids &&
        ((sequence < 128 && length == sequence) || (sequence >= 128 && length == 128))),
))]
pub fn receipt_window(sequence: u64, length: usize, valid_ids: bool) -> bool {
    sequence <= 9007199254740991
        && valid_ids
        && (if sequence < 128 {
            length as u64 == sequence
        } else {
            length == 128
        })
}

/// A truncated review list could hide the only round an account may review.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (rows <= 4096)))]
pub fn complete_research_page(rows: usize) -> bool {
    rows <= 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(emit => ensures
    emit == (!health || status < 200 || status >= 300),
))]
pub fn record_latency(health: bool, status: u16) -> bool {
    !health || !(200..300).contains(&status)
}

/// Only an authenticated account whose original submission succeeded renews its activity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (200 <= status && status < 300) ==> result == owner,
    (status < 200 || status >= 300) ==> result.is_none(),
))]
pub fn observed_submission_owner<T>(status: u16, owner: Option<T>) -> Option<T> {
    if (200..300).contains(&status) {
        owner
    } else {
        None
    }
}

/// Keep the existing per-server pool budget unless the operator supplies a positive size.
#[cfg_attr(verus_keep_ghost, verus_spec(size => ensures
    configured.is_none() ==> size == Some(8u32),
    configured == Some(0u32) ==> size.is_none(),
    configured.is_some() && configured != Some(0u32) ==> size == configured,
))]
pub fn mongo_pool_size(configured: Option<u32>) -> Option<u32> {
    match configured {
        None => Some(8),
        Some(0) => None,
        Some(size) => Some(size),
    }
}

/// An explicit configuration overrides the default embedded in the MongoDB URI.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    explicit.is_some() ==> selected == explicit,
    explicit.is_none() ==> selected == uri,
))]
pub fn configured_database<T>(explicit: Option<T>, uri: Option<T>) -> Option<T> {
    match explicit {
        Some(value) => Some(value),
        None => uri,
    }
}

pub enum OrganizationConfig {
    Ready,
    InvalidOrigin,
    ScopeMismatch,
    InvalidOrganization,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is InvalidOrigin) == !origin_path,
    (result is ScopeMismatch) == (origin_path && conflicting_scopes),
    (result is InvalidOrganization) == (origin_path && !conflicting_scopes && valid == Some(false)),
    (result is Ready) == (origin_path && !conflicting_scopes && valid != Some(false)),
))]
pub fn organization_config(
    origin_path: bool,
    valid: Option<bool>,
    conflicting_scopes: bool,
) -> OrganizationConfig {
    if !origin_path {
        OrganizationConfig::InvalidOrigin
    } else if conflicting_scopes {
        OrganizationConfig::ScopeMismatch
    } else if valid == Some(false) {
        OrganizationConfig::InvalidOrganization
    } else {
        OrganizationConfig::Ready
    }
}

/// The published app configuration may disclose the service only for the hosted issuer.
#[cfg_attr(verus_keep_ghost, verus_spec(exposed => ensures
    hosted == Some(true) ==> exposed == service,
    hosted != Some(true) ==> exposed.is_none(),
))]
pub fn public_service<T>(hosted: Option<bool>, service: Option<T>) -> Option<T> {
    if hosted == Some(true) {
        service
    } else {
        None
    }
}

/// A supplied locale must be registered. Absence selects the site's default.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    provided ==> selected == registered,
    !provided ==> selected == Some(default),
))]
pub fn requested_locale<T>(provided: bool, registered: Option<T>, default: T) -> Option<T> {
    if provided {
        registered
    } else {
        Some(default)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(second => ensures
    same ==> second.is_none(), !same ==> second == Some(default),
))]
pub fn fallback_locale<T>(same: bool, default: T) -> Option<T> {
    if same {
        None
    } else {
        Some(default)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (!app_secret || !same_secret)))]
pub fn separate_webhook_secrets(app_secret: bool, same_secret: bool) -> bool {
    !app_secret || !same_secret
}

pub enum Citation<T> {
    AlreadyPublished,
    Recover(T),
    PublishCandidate,
}

/// Reserve an eligible prior citation before accepting a new candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures
    (choice is AlreadyPublished) == decided,
    (choice is PublishCandidate) == (!decided && prior.is_none()),
    (choice is Recover) == (!decided && prior.is_some()),
    !decided ==> (prior matches Some(p) ==> choice == Citation::Recover(p)),
))]
pub fn first_citation<T>(decided: bool, prior: Option<T>) -> Citation<T> {
    if decided {
        Citation::AlreadyPublished
    } else if let Some(record) = prior {
        Citation::Recover(record)
    } else {
        Citation::PublishCandidate
    }
}

pub enum RequestLog<C, F> {
    Credentials(C),
    Catalog(F),
    Error,
    Warning,
    Debug,
    Info,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is Credentials) == ((status == 401 || status == 403) && headers.is_some()),
    (!(result is Credentials) && failure.is_some()) == (result is Catalog),
    !(result is Credentials) && !(result is Catalog) ==> (
        ((result is Error) == (500 <= status < 600))
        && ((result is Warning) == (400 <= status < 500))
        && ((result is Debug) == (health && 200 <= status < 300))
        && ((result is Info) == (!(400 <= status < 600) && !(health && 200 <= status < 300)))),
    result matches RequestLog::Credentials(v) ==> headers == Some(v),
    result matches RequestLog::Catalog(v) ==> failure == Some(v),
))]
pub fn request_log<C, F>(
    status: u16,
    headers: Option<C>,
    failure: Option<F>,
    health: bool,
) -> RequestLog<C, F> {
    if matches!(status, 401 | 403) {
        if let Some(flags) = headers {
            return RequestLog::Credentials(flags);
        }
    }
    if let Some(catalog) = failure {
        RequestLog::Catalog(catalog)
    } else if (500..600).contains(&status) {
        RequestLog::Error
    } else if (400..500).contains(&status) {
        RequestLog::Warning
    } else if !record_latency(health, status) {
        RequestLog::Debug
    } else {
        RequestLog::Info
    }
}

/// A socket may change work state, but never its session or its model family.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (!registered || (same_session && same_family)),
))]
pub fn valid_research_update(registered: bool, same_session: bool, same_family: bool) -> bool {
    !registered || (same_session && same_family)
}

/// Only a verified Pong for the same active collaborative offer allows a
/// reduction in recommendation weight. Neither threshold cancels a ticket.
#[cfg_attr(verus_keep_ghost, verus_spec(res => ensures
    res.0 == (age_ms >= 60_000),
    res.1 == (enabled && confirmed && collaborative && age_ms >= 120_000),
    res.1 ==> res.0,
))]
pub fn research_heartbeat(
    age_ms: i64,
    confirmed: bool,
    collaborative: bool,
    enabled: bool,
) -> (bool, bool) {
    (
        age_ms >= 60_000,
        enabled && confirmed && collaborative && age_ms >= 120_000,
    )
}

pub enum ClaimReply {
    Ticket,
    Empty,
    Restricted,
    Unconfirmed,
}

/// A transport failure cannot rule out a committed reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Ticket) == (success && ticket),
    (r is Empty) == (success && !ticket && empty),
    (r is Restricted) == (!success && forbidden),
    (r is Unconfirmed) == ((!success && !forbidden) || (success && !ticket && !empty)),
))]
pub fn claim_reply(success: bool, ticket: bool, empty: bool, forbidden: bool) -> ClaimReply {
    if success && ticket {
        ClaimReply::Ticket
    } else if success && empty {
        ClaimReply::Empty
    } else if !success && forbidden {
        ClaimReply::Restricted
    } else {
        ClaimReply::Unconfirmed
    }
}

pub enum ResearchIntake {
    Online,
    Unknown,
    Lost,
    None,
}

/// Describe observed connections only. Missing telemetry bypasses this decision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is Online) == (online > 0),
    (result is Unknown) == (online == 0 && unknown > 0),
    (result is Lost) == (online == 0 && unknown == 0 && lost > 0),
    (result is None) == (online == 0 && unknown == 0 && lost == 0),
))]
pub fn research_intake(online: usize, unknown: usize, lost: usize) -> ResearchIntake {
    if online > 0 {
        ResearchIntake::Online
    } else if unknown > 0 {
        ResearchIntake::Unknown
    } else if lost > 0 {
        ResearchIntake::Lost
    } else {
        ResearchIntake::None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    complete == (!warmup && !gap && !truncated),
))]
pub fn history_complete(warmup: bool, gap: bool, truncated: bool) -> bool {
    !warmup && !gap && !truncated
}

pub enum ResearchWait {
    Daily,
    Recent,
    Ineligible,
    NotSubscribed,
    Empty,
}

#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures
    (reason is Daily) == (choices && only_discovery),
    (reason is Recent) == (choices && !only_discovery),
    (reason is Ineligible) == (!choices && filtered_review),
    (reason is NotSubscribed) == (!choices && !filtered_review && other_work),
    (reason is Empty) == (!choices && !filtered_review && !other_work),
))]
pub fn research_wait(
    choices: bool,
    only_discovery: bool,
    filtered_review: bool,
    other_work: bool,
) -> ResearchWait {
    if choices {
        if only_discovery {
            ResearchWait::Daily
        } else {
            ResearchWait::Recent
        }
    } else if filtered_review {
        ResearchWait::Ineligible
    } else if other_work {
        ResearchWait::NotSubscribed
    } else {
        ResearchWait::Empty
    }
}

/// Offered, received and accepted are the only non-terminal delivery states.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == ((offered && receive)
        || (received && (accept || skip))
        || (accepted && (skip || complete))),
))]
pub fn research_transition(
    offered: bool,
    received: bool,
    accepted: bool,
    receive: bool,
    accept: bool,
    skip: bool,
    complete: bool,
) -> bool {
    (offered && receive) || (received && (accept || skip)) || (accepted && (skip || complete))
}

/// A session can work alongside other sessions, but the review slot and the
/// daily discovery batch belong to the account.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (!recent && !in_flight && !(review && reviewing) && !(discovery && seen_today)),
))]
pub fn research_candidate_allowed(
    recent: bool,
    in_flight: bool,
    review: bool,
    reviewing: bool,
    discovery: bool,
    seen_today: bool,
) -> bool {
    !recent && !in_flight && !(review && reviewing) && !(discovery && seen_today)
}

/// Circular scheduling across four task categories, starting after the last one.
#[cfg_attr(verus_keep_ghost, verus_spec(rank => requires
    index < 4, previous < 4,
    ensures rank < 4, (rank == 3) == (index == previous),
        index > previous ==> rank as int == index as int - previous as int - 1,
        index <= previous ==> rank as int == index as int + 3 - previous as int,
))]
pub fn research_rank(index: usize, previous: usize) -> usize {
    if index > previous {
        index - previous - 1
    } else {
        index + 3 - previous
    }
}

/// Within a task, prefer smaller active groups. At equal load, resume immediately
/// after the previous item before considering the wrapped prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures
    key.0 == active,
    key.1 == (previous.is_some() && index <= previous.unwrap()),
    key.2 == index,
))]
pub fn research_position(active: u64, index: usize, previous: Option<usize>) -> (u64, bool, usize) {
    (
        active,
        matches!(previous, Some(last) if index <= last),
        index,
    )
}

/// Match events in the half-open accounting window, including the observed instant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == (after < at && at <= observed)
))]
pub fn history_window(after: i64, at: i64, observed: i64) -> bool {
    after < at && at <= observed
}

pub enum SocketEvent {
    Pong,
    Ping,
    Other,
    Tick,
}
pub enum SocketStep {
    Wait(bool),
    SendPing,
    Close,
}

/// A heartbeat requires a pong before the next tick. Client pings do not acknowledge it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    (step is Close) == ((event is Other) || ((event is Tick) && awaiting_pong)),
    (step is SendPing) == ((event is Tick) && !awaiting_pong),
    (step == SocketStep::Wait(true)) == ((event is Ping) && awaiting_pong),
    (step == SocketStep::Wait(false)) == ((event is Pong) || ((event is Ping) && !awaiting_pong)),
))]
pub fn socket_step(awaiting_pong: bool, event: SocketEvent) -> SocketStep {
    match event {
        SocketEvent::Pong => SocketStep::Wait(false),
        SocketEvent::Ping => SocketStep::Wait(awaiting_pong),
        SocketEvent::Other => SocketStep::Close,
        SocketEvent::Tick if awaiting_pong => SocketStep::Close,
        SocketEvent::Tick => SocketStep::SendPing,
    }
}

/// Charge one admission to the current one-second origin window. Reset on a new window.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    (next.is_some()) == (limit > 0 && (!same_window || used < limit)),
    next matches Some(n) ==> n <= limit && n > 0,
    next matches Some(n) ==> !same_window || n as int == used as int + 1,
    !same_window && limit > 0 ==> next == Some(1u32),
))]
pub(crate) fn origin_window_count(same_window: bool, used: u32, limit: u32) -> Option<u32> {
    let current = if same_window { used } else { 0 };
    if current < limit {
        Some(current + 1)
    } else {
        None
    }
}

/// A page holds at most one checkout at a time. Preserve at least one handler
/// for other routes even when the configured pool is larger than the server.
#[cfg_attr(verus_keep_ghost, verus_spec(n => ensures
    pool == 0 ==> n == 1,
    0 < pool && pool < 32 ==> n == pool,
    pool >= 32 ==> n == 31,
    1 <= n && n < 32,
))]
pub(crate) fn page_read_slots(pool: u32) -> usize {
    if pool == 0 {
        1
    } else if pool < 32 {
        pool as usize
    } else {
        31
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures
    (read && page) ==> seconds == 2,
    (!read || !page) ==> seconds == 0,
))]
pub(crate) fn page_wait_seconds(read: bool, page: bool) -> u64 {
    if read && page {
        2
    } else {
        0
    }
}

/// Only the two GETs used to start a private watcher can wait for general admission.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures
    (get && (access || dispatch)) ==> seconds == 2,
    (!get || (!access && !dispatch)) ==> seconds == 0,
))]
pub(crate) fn research_wait_seconds(get: bool, access: bool, dispatch: bool) -> u64 {
    if get && (access || dispatch) {
        2
    } else {
        0
    }
}

/// Mutations, authentication flows, and administrator exports retain the platform's
/// five-minute request budget, including reads awaiting the catalog migration.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures
    (read && !export && !auth && (!uses_evidence || ready)) ==> seconds == 20,
    (!read || export || auth || (uses_evidence && !ready)) ==> seconds == 300,
))]
pub(crate) fn origin_deadline_seconds(
    read: bool,
    export: bool,
    auth: bool,
    uses_evidence: bool,
    ready: bool,
) -> u64 {
    if read && !export && !auth && (!uses_evidence || ready) {
        20
    } else {
        300
    }
}

pub(crate) enum OriginLane {
    Health,
    Catalog,
    Votes,
    Auth,
    Other,
}

/// Only the health probe bypasses concurrency admission. Catalog, vote and
/// authentication traffic each charge their own origin-wide counter.
#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures
    (lane is Health) == health,
    (lane is Catalog) == (!health && catalog),
    (lane is Votes) == (!health && !catalog && vote),
    (lane is Auth) == (!health && !catalog && !vote && auth),
    (lane is Other) == (!health && !catalog && !vote && !auth),
))]
pub(crate) fn origin_lane(health: bool, catalog: bool, vote: bool, auth: bool) -> OriginLane {
    if health {
        OriginLane::Health
    } else if catalog {
        OriginLane::Catalog
    } else if vote {
        OriginLane::Votes
    } else if auth {
        OriginLane::Auth
    } else {
        OriginLane::Other
    }
}

/// Only anonymous successful reads of explicitly shared routes may enter an HTTP cache.
#[cfg_attr(verus_keep_ghost, verus_spec(share => ensures
    share == (public_route && read && !identified && status == 200 && !reserved_response),
))]
pub fn share_public_response(
    public_route: bool,
    read: bool,
    identified: bool,
    status: u16,
    reserved_response: bool,
) -> bool {
    public_route && read && !identified && status == 200 && !reserved_response
}
