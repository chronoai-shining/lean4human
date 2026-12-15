//! Decisions taken on an original problem document, provider attempt or admitted target.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures
    total.is_some() <==> create as int + local as int + external_edges as int + derived as int <= u64::MAX as int,
    total matches Some(value) ==> value as int == create as int + local as int + external_edges as int + derived as int,
))]
pub(crate) fn edge_counts_summary(
    create: u64,
    local: u64,
    external_edges: u64,
    derived: u64,
) -> Option<u64> {
    create
        .checked_add(local)?
        .checked_add(external_edges)?
        .checked_add(derived)
}

#[cfg_attr(verus_keep_ghost, verus_spec(charted => ensures
    charted == (create > 0 || local > 0 || external_edges > 0 || derived > 0),
    create == 0 && (local > 0 || external_edges > 0 || derived > 0) ==> charted,
))]
pub(crate) fn has_charted_knowledge_edges(
    create: u64,
    local: u64,
    external_edges: u64,
    derived: u64,
) -> bool {
    create > 0 || local > 0 || external_edges > 0 || derived > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures visible == has_decision_slot))]
pub(crate) fn round_pseudonym_visible(has_decision_slot: bool) -> bool {
    has_decision_slot
}

#[cfg_attr(verus_keep_ghost, verus_spec(charted => ensures charted == (owner && accepted_phase)))]
pub(crate) fn counts_toward_paper_honors(owner: bool, accepted_phase: bool) -> bool {
    owner && accepted_phase
}

#[cfg_attr(verus_keep_ghost, verus_spec(public => ensures
    public == (listed_phase || (changes_requested && versioned)),
))]
pub(crate) fn round_in_public_directory(
    listed_phase: bool,
    changes_requested: bool,
    versioned: bool,
) -> bool {
    listed_phase || (changes_requested && versioned)
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures
    fields.0 == ((create || local) && ready),
    fields.1 == (create && !ready),
    !(fields.0 && fields.1),
))]
pub(crate) fn topology_problem_fields(create: bool, local: bool, ready: bool) -> (bool, bool) {
    ((create || local) && ready, create && !ready)
}

#[cfg_attr(verus_keep_ghost, verus_spec(take => ensures
    take == match (candidate, current) {
        (Some(a), Some(b)) => if a == b { preferred_round } else if latest { a > b } else { a < b },
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => preferred_round,
    },
))]
pub(crate) fn prefer_paper_evidence(
    latest: bool,
    candidate: Option<i64>,
    current: Option<i64>,
    preferred_round: bool,
) -> bool {
    match (candidate, current) {
        (Some(a), Some(b)) if a != b => {
            if latest {
                a > b
            } else {
                a < b
            }
        }
        (Some(_), None) => true,
        (None, Some(_)) => false,
        _ => preferred_round,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum QuotaRejection {
    Paused(i64),
    Unconfirmed,
}

/// Interpret the quota actor's reply before any HTTP I/O.
#[cfg_attr(verus_keep_ghost, verus_spec(rejection => ensures
    (rejection is None) == (deadline matches Ok(None)),
    (rejection matches Some(QuotaRejection::Unconfirmed)) == (deadline is Err),
    deadline matches Ok(Some(until)) ==> rejection matches Some(QuotaRejection::Paused(at)) && at == until,
))]
pub(crate) fn quota_rejection(deadline: Result<Option<i64>, ()>) -> Option<QuotaRejection> {
    match deadline {
        Ok(None) => None,
        Ok(Some(until)) => Some(QuotaRejection::Paused(until)),
        Err(()) => Some(QuotaRejection::Unconfirmed),
    }
}

/// A confirmed pause blocks new requests until both the installation and resource are eligible.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> installation > now || resource > now,
    r matches Some(deadline) ==> deadline >= installation && deadline >= resource
        && (deadline == installation || deadline == resource),
))]
pub(crate) fn quota_pause(installation: i64, resource: i64, now: i64) -> Option<i64> {
    let until = if installation > resource {
        installation
    } else {
        resource
    };
    if until > now {
        Some(until)
    } else {
        None
    }
}

/// Choose the latest applicable provider deadline. Relative delays saturate and
/// the 60-second fallback is used only when neither applicable header was supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ({
    let reset = if exhausted { reset } else { None };
    let deadline: int = match retry_after {
        Some(seconds) => {
            let relative = vstd::math::min(i64::MAX as int, now as int + vstd::math::max(seconds as int, 1));
            match reset {
                Some(timestamp) => vstd::math::max(relative, timestamp as int),
                None => relative,
            }
        },
        None => match reset {
            Some(timestamp) => timestamp as int,
            None => vstd::math::min(i64::MAX as int, now as int + 60),
        },
    };
    (result is Some <==> deadline > now)
        && (result matches Some(until) ==> until == deadline)
}),))]
pub(crate) fn quota_deadline(
    now: i64,
    retry_after: Option<i64>,
    exhausted: bool,
    reset: Option<i64>,
) -> Option<i64> {
    let reset = if exhausted { reset } else { None };
    let until = match (retry_after, reset) {
        (None, Some(timestamp)) => timestamp,
        (retry_after, reset) => {
            let seconds = retry_after.unwrap_or(60).max(1);
            let relative = now.checked_add(seconds).unwrap_or(i64::MAX);
            match reset {
                Some(timestamp) => relative.max(timestamp),
                None => relative,
            }
        }
    };
    if until > now {
        Some(until)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum QuotaScope {
    Available,
    Resource,
    Installation,
}

/// Retry-After on a throttled request and secondary limits apply across resources.
/// A primary limit or an exhausted header without a secondary signal affects only its bucket.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Available) == !(exhausted || primary || secondary || throttled || (forbidden && retry_after)),
    (r is Resource) == ((exhausted || primary) && !secondary && !retry_after),
    (r is Installation) == (secondary || ((exhausted || primary || throttled || forbidden) && retry_after)
        || (throttled && !exhausted && !primary)),
))]
pub(crate) fn quota_scope(
    exhausted: bool,
    primary: bool,
    secondary: bool,
    retry_after: bool,
    throttled: bool,
    forbidden: bool,
) -> QuotaScope {
    if secondary || retry_after && (exhausted || primary || throttled || forbidden) {
        QuotaScope::Installation
    } else if exhausted || primary {
        QuotaScope::Resource
    } else if throttled {
        QuotaScope::Installation
    } else {
        QuotaScope::Available
    }
}

/// Configured GitHub organization names must fit a single account path component.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (0 < name.len() <= 39 && name@[0] != 45 && name@[name.len() - 1] != 45 &&
        forall|i:int| 0 <= i < name.len() ==> ({
            let b = #[trigger] name@[i];
            48 <= b <= 57 || 65 <= b <= 90 || 97 <= b <= 122 || b == 45
        })),
))]
pub(crate) fn valid_repository_owner(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > 39 || name[0] == 45 || name[name.len() - 1] == 45 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= name.len(), forall|j:int| 0 <= j < i ==> ({
            let b = #[trigger] name@[j];
            48 <= b <= 57 || 65 <= b <= 90 || 97 <= b <= 122 || b == 45
        }),
        decreases name.len() - i,
    ))]
    while i < name.len() {
        if !matches!(name[i], 48..=57 | 65..=90 | 97..=122 | 45) {
            return false;
        }
        i += 1;
    }
    true
}

/// A balance entry alone does not grant access to restricted paper metadata.
/// Preserve context for a participant who already holds their own report or ticket.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r <==> readable || own_report || own_ticket,
))]
pub(crate) fn activity_context(readable: bool, own_report: bool, own_ticket: bool) -> bool {
    readable || own_report || own_ticket
}

/// The first component counts a scientific review. Explicit finding receipts
/// determine confirmed work on new rounds; older rounds recorded only a ballot.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r.0 == !material_only,
    r.1 == (!material_only && changes_requested && earned_credit
        && (match own_confirmed_finding { Some(confirmed) => confirmed, None => voted_against })),
))]
pub(crate) fn review_honors(
    material_only: bool,
    changes_requested: bool,
    earned_credit: bool,
    voted_against: bool,
    own_confirmed_finding: Option<bool>,
) -> (bool, bool) {
    let confirmed = own_confirmed_finding.unwrap_or(voted_against);
    (
        !material_only,
        !material_only && changes_requested && earned_credit && confirmed,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(show => ensures
    show == (changes_requested && last_was_material_handback),
))]
pub(crate) fn returned_for_materials(
    changes_requested: bool,
    last_was_material_handback: bool,
) -> bool {
    changes_requested && last_was_material_handback
}

#[path = "publication_policy/assignment.rs"]
pub(crate) mod assignment;
#[path = "publication_policy/discovery.rs"]
pub(crate) mod discovery;
#[path = "papers/execution_policy.rs"]
pub(crate) mod paper_execution;
#[path = "publication_policy/paper_relations.rs"]
pub(crate) mod paper_relations;
#[path = "publication_policy/paper_supplements.rs"]
pub(crate) mod paper_supplements;
#[path = "publication_policy/paper_tree.rs"]
pub(crate) mod paper_tree;
#[path = "publication_policy/paper_workflow.rs"]
pub(crate) mod paper_workflow;
#[path = "publication_policy/revisions.rs"]
pub(crate) mod revisions;
#[path = "publication_policy/work_tree.rs"]
pub(crate) mod work_tree;

/// A contents-read session may join a shared GET only within its minted repository scope.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (repository != 0 && (token_repository is None || token_repository == Some(repository))),
))]
pub(crate) fn file_read_scope(repository: u64, token_repository: Option<u64>) -> bool {
    repository != 0
        && match token_repository {
            Some(id) => id == repository,
            None => true,
        }
}

/// Release the verified caller identity only when the current action policy grants access.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> allowed,
    r matches Some(publisher) ==> publisher == caller,
))]
pub(crate) fn admitted_publisher<T>(allowed: bool, caller: T) -> Option<T> {
    if allowed {
        Some(caller)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Publish {
    AlreadyFrozen,
    Freeze,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is AlreadyFrozen) == (assigned && published == Some(request)),
    (r is Freeze) == (!(assigned && published == Some(request)) && draft && !has_id && stored == request),
    (r is Conflict) == (!(assigned && published == Some(request)) && (!draft || has_id || stored != request)),
))]
pub(crate) fn publish(
    request: i64,
    stored: i64,
    published: Option<i64>,
    draft: bool,
    has_id: bool,
    assigned: bool,
) -> Publish {
    if assigned && matches!(published, Some(original) if original == request) {
        Publish::AlreadyFrozen
    } else if draft && !has_id && stored == request {
        Publish::Freeze
    } else {
        Publish::Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == (0 <= rev < 9_007_199_254_740_991int)))]
pub(crate) fn writable_revision(rev: i64) -> bool {
    (0..9_007_199_254_740_991).contains(&rev)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == (title && statement && lean)))]
pub(crate) fn freezable(title: bool, statement: bool, lean: bool) -> bool {
    title && statement && lean
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Recovery {
    Read,
    Resume,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Read) == (assigned && ready),
    (r is Resume) == (assigned && !ready && resumable && revision && frozen),
    (r is Reject) == (!assigned || (!ready && !(resumable && revision && frozen))),
))]
pub(crate) fn recovery(
    assigned: bool,
    ready: bool,
    resumable: bool,
    revision: bool,
    frozen: bool,
) -> Recovery {
    if assigned && ready {
        Recovery::Read
    } else if assigned && resumable && revision && frozen {
        Recovery::Resume
    } else {
        Recovery::Reject
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Collision<T> {
    LongerPrefix,
    Replay(T),
    DifferentContent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is LongerPrefix) == (original is None),
    (r is Replay) == (original is Some && same_digest),
    r matches Collision::Replay(document) ==> Some(document) == original,
    (r is DifferentContent) == (original is Some && !same_digest),
))]
pub(crate) fn id_collision<T>(original: Option<T>, same_digest: bool) -> Collision<T> {
    match original {
        None => Collision::LongerPrefix,
        Some(document) if same_digest => Collision::Replay(document),
        Some(_) => Collision::DifferentContent,
    }
}

/// ObjectId has an eight-character timestamp followed by sixteen hex digits.
/// Each available prefix consumes a progressively longer suffix of those digits.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> attempt < 7,
    r matches Some(width) ==> width == 4 + 2 * attempt as int && 4 <= width <= 16 && width % 2 == 0,
))]
pub(crate) fn suffix_width(attempt: usize) -> Option<usize> {
    if attempt < 7 {
        Some(4 + 2 * attempt)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == (4 <= width <= 16 && width % 2 == 0)))]
pub(crate) fn valid_suffix_width(width: usize) -> bool {
    (4..=16).contains(&width) && width.is_multiple_of(2)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == (code == 400 || code == 401 || code == 403 || code == 404 || code == 429)))]
pub(crate) fn generation_rejected(code: u16) -> bool {
    matches!(code, 400 | 401 | 403 | 404 | 429)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (administrator && has_lookup),
))]
pub(crate) fn confirm_absent_creation(administrator: bool, has_lookup: bool) -> bool {
    administrator && has_lookup
}

#[cfg_attr(verus_keep_ghost, verus_spec(reissue => ensures
    reissue == (confirmed && missing && same_template),
))]
pub(crate) fn reissue_generation(confirmed: bool, missing: bool, same_template: bool) -> bool {
    confirmed && missing && same_template
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct Repository {
    pub id: u64,
    pub owner: bool,
    pub name: bool,
    pub public: bool,
    pub template: bool,
    pub saved_id_matches: Option<bool>,
    pub marker_matches: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (p.id > 0 && p.owner && p.name && p.public && p.template &&
        match p.saved_id_matches { Some(same) => same, None => p.marker_matches }),
))]
pub(crate) fn own_repository(p: Repository) -> bool {
    p.id > 0
        && p.owner
        && p.name
        && p.public
        && p.template
        && match p.saved_id_matches {
            Some(same) => same,
            None => p.marker_matches,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == (parents == 0 && same_tree)))]
pub(crate) fn initial_commit(parents: usize, same_tree: bool) -> bool {
    parents == 0 && same_tree
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Persist {
    Ready,
    Failed,
    Provisioning,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Ready) == target, (r is Failed) == (!target && failure), (r is Provisioning) == (!target && !failure),
))]
pub(crate) fn persist(target: bool, failure: bool) -> Persist {
    if target {
        Persist::Ready
    } else if failure {
        Persist::Failed
    } else {
        Persist::Provisioning
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Target {
    Waiting,
    Ready,
    WorkspaceConflict,
    InvalidAdmission,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Waiting) == ((count == 0 && !primary) || (count == 1 && valid_id && (!primary || same_id) && preparing)),
    (r is Ready) == (count == 1 && valid_id && (!primary || same_id) && !preparing && ready && kind),
    (r is WorkspaceConflict) == (count > 1 || (count == 0 && primary) || (count == 1 && (!valid_id || (primary && !same_id)))),
    (r is InvalidAdmission) == (count == 1 && valid_id && (!primary || same_id) && !preparing && (!ready || !kind)),
))]
pub(crate) fn target(
    count: usize,
    primary: bool,
    same_id: bool,
    valid_id: bool,
    preparing: bool,
    ready: bool,
    kind: bool,
) -> Target {
    if count == 0 && !primary {
        Target::Waiting
    } else if count != 1 || !valid_id || (primary && !same_id) {
        Target::WorkspaceConflict
    } else if preparing {
        Target::Waiting
    } else if ready && kind {
        Target::Ready
    } else {
        Target::InvalidAdmission
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct Run {
    pub id: u64,
    pub attempt: i128,
    pub workflow: u64,
    pub repository: u64,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct RunEvidence {
    pub id: Option<u64>,
    pub attempt: Option<i128>,
    pub workflow: Option<u64>,
    pub repository: Option<u64>,
    pub source: Option<u64>,
    pub head: bool,
    pub branch: bool,
    pub path: bool,
    pub completed: bool,
    pub success: bool,
    pub event: bool,
}
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (e.id == Some(p.id) && e.attempt == Some(p.attempt) && e.workflow == Some(p.workflow)
       && e.repository == Some(p.repository) && e.source == Some(p.repository)
       && e.head && e.branch && e.path && e.completed && e.success && e.event),
))]
pub(crate) fn matches_run(p: Run, e: RunEvidence) -> bool {
    matches!(e.id,Some(id) if id==p.id)
        && matches!(e.attempt,Some(n) if n==p.attempt)
        && matches!(e.workflow,Some(id) if id==p.workflow)
        && matches!(e.repository,Some(id) if id==p.repository)
        && matches!(e.source,Some(id) if id==p.repository)
        && e.head
        && e.branch
        && e.path
        && e.completed
        && e.success
        && e.event
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (user_id && login && (maintainer || (write && maintain_role))),
))]
pub(crate) fn owner_admission(
    user_id: bool,
    login: bool,
    maintainer: bool,
    write: bool,
    maintain_role: bool,
) -> bool {
    user_id && login && (maintainer || (write && maintain_role))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct Installation {
    pub owner: bool,
    pub owner_id: u64,
    pub organization: bool,
    pub app: bool,
    pub installation: bool,
    pub all_repositories: bool,
    pub active: bool,
    pub metadata: bool,
    pub creation: bool,
    pub contents: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (p.owner && p.owner_id > 0 && p.organization && p.app && p.installation && p.all_repositories
        && p.active && p.metadata && p.creation && p.contents),
))]
pub(crate) fn can_generate(p: Installation) -> bool {
    p.owner
        && p.owner_id > 0
        && p.organization
        && p.app
        && p.installation
        && p.all_repositories
        && p.active
        && p.metadata
        && p.creation
        && p.contents
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (id > 0 && web && active && config && (legacy || complete)),
))]
pub(crate) fn managed_hook(
    id: u64,
    web: bool,
    active: bool,
    config: bool,
    legacy: bool,
    complete: bool,
) -> bool {
    id > 0 && web && active && config && (legacy || complete)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Pages {
    Create,
    Reuse,
    Update,
    Reject,
}
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Create) == missing,
    (r is Reuse) == (!missing && workflow),
    (r is Update) == (!missing && !workflow && legacy),
    (r is Reject) == (!missing && !workflow && !legacy),
))]
pub(crate) fn pages(missing: bool, workflow: bool, legacy: bool) -> Pages {
    if missing {
        Pages::Create
    } else if workflow {
        Pages::Reuse
    } else if legacy {
        Pages::Update
    } else {
        Pages::Reject
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (disposition && no_omissions && original_scope && distinct_reviewer && producer && reviewer),
))]
pub(crate) fn supports_source(
    disposition: bool,
    no_omissions: bool,
    original_scope: bool,
    distinct_reviewer: bool,
    producer: bool,
    reviewer: bool,
) -> bool {
    disposition && no_omissions && original_scope && distinct_reviewer && producer && reviewer
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (schema && environment && sole_target && closed_proposition),
))]
pub(crate) fn elaborated(
    schema: bool,
    environment: bool,
    sole_target: bool,
    closed_proposition: bool,
) -> bool {
    schema && environment && sole_target && closed_proposition
}

/// Inputs to the immutable version's contributor snapshot, before the
/// storage adapter canonicalizes the list with sort and dedup.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r@ == inherited@.push(owner) + corrections@,
))]
pub(crate) fn paper_version_authors<T>(
    mut inherited: Vec<T>,
    owner: T,
    mut corrections: Vec<T>,
) -> Vec<T> {
    inherited.push(owner);
    inherited.append(&mut corrections);
    inherited
}

/// A stored vote projected from the exact round being reviewed. A receipt
/// exists only for the calling account and compares the entire saved report.
#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct PriorPaperVote {
    pub receipt_matches: Option<bool>,
    pub supports: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum PaperVoteHistory {
    New(usize),
    Recorded,
    Conflict,
}

#[cfg(verus_keep_ghost)]
verus! {
    spec fn paper_support_count(votes: Seq<PriorPaperVote>, end: nat) -> nat
        decreases end
    {
        if end == 0 { 0 } else {
            let index = end - 1;
            paper_support_count(votes, index as nat)
                + if votes[index].supports { 1nat } else { 0nat }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is New) == (forall|i:int| 0 <= i < votes.len() ==> votes@[i].receipt_matches.is_none()),
    r matches PaperVoteHistory::New(n) ==> n == paper_support_count(votes@, votes.len() as nat),
    (r is Recorded) == (exists|i:int| 0 <= i < votes.len() && votes@[i].receipt_matches == Some(true)
        && (forall|j:int| 0 <= j < i ==> votes@[j].receipt_matches.is_none())),
    (r is Conflict) == (exists|i:int| 0 <= i < votes.len() && votes@[i].receipt_matches == Some(false)
        && (forall|j:int| 0 <= j < i ==> votes@[j].receipt_matches.is_none())),
))]
pub(crate) fn paper_vote_history(votes: &[PriorPaperVote]) -> PaperVoteHistory {
    let mut support = 0;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= votes.len(), support <= i,
            support == paper_support_count(votes@, i as nat),
            forall|j:int| 0 <= j < i ==> votes@[j].receipt_matches.is_none(),
        decreases votes.len() - i,
    ))]
    while i < votes.len() {
        let vote = votes[i];
        if let Some(same) = vote.receipt_matches {
            return if same {
                PaperVoteHistory::Recorded
            } else {
                PaperVoteHistory::Conflict
            };
        }
        if vote.supports {
            support += 1;
        }
        i += 1;
    }
    PaperVoteHistory::New(support)
}

/// The persisted counter is a BSON Int32. Check its range before recording
/// the additional ballot so a corrupt or out-of-range count cannot wrap.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> previous + (if supports {1int} else {0int}) <= i32::MAX,
    r matches Some(n) ==> n == previous + (if supports {1int} else {0int}),
))]
pub(crate) fn paper_total_approvals(previous: usize, supports: bool) -> Option<i32> {
    let previous = i32::try_from(previous).ok()?;
    previous.checked_add(supports as i32)
}

/// The adapter derives the two identity facts from the signed account and the
/// stored version owner, ancestors and credited correction authors.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (reviewable && live_assignment && !is_owner && !is_contributor),
))]
pub(crate) fn paper_vote_eligible(
    reviewable: bool,
    live_assignment: bool,
    is_owner: bool,
    is_contributor: bool,
) -> bool {
    reviewable && live_assignment && !is_owner && !is_contributor
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (if adjudicating { response == Some(true) } else { response.is_none() }),
))]
pub(crate) fn paper_response_allowed(adjudicating: bool, response: Option<bool>) -> bool {
    if adjudicating {
        response == Some(true)
    } else {
        response.is_none()
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (prior && faithful && (findings_v1 || resolved) && same_kind && same_target),
))]
pub(crate) fn paper_point_support(
    findings_v1: bool,
    prior: bool,
    faithful: bool,
    resolved: bool,
    same_kind: bool,
    same_target: bool,
) -> bool {
    prior && faithful && (findings_v1 || resolved) && same_kind && same_target
}

/// Select the transition for a new, evidence-checked ballot on its bound round.
/// The caller admits at most one ballot per eligible account and supplies the
/// affirmative total including this ballot. A referee must address the open objection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum PaperDecision {
    Continue,
    Adjudicate,
    Resume,
    ConfirmObjection,
    Return,
    Verify,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Verify) == (supports && approvals >= required && !unresolved),
    (r is ConfirmObjection) == (!supports && adjudicating),
    (r is Adjudicate) == (!supports && !adjudicating && !exhausted),
    (r is Resume) == (supports && adjudicating && approvals < required && !exhausted),
    (r is Continue) == (supports && !adjudicating && approvals < required && !exhausted),
    (r is Return) == ((supports && approvals >= required && unresolved)
        || (exhausted && ((supports && approvals < required) || (!supports && !adjudicating)))),
))]
pub(crate) fn paper_decision(
    supports: bool,
    adjudicating: bool,
    approvals: usize,
    required: usize,
    unresolved: bool,
    exhausted: bool,
) -> PaperDecision {
    if adjudicating && !supports {
        PaperDecision::ConfirmObjection
    } else if supports && approvals >= required {
        if unresolved {
            PaperDecision::Return
        } else {
            PaperDecision::Verify
        }
    } else if exhausted {
        PaperDecision::Return
    } else if !supports {
        PaperDecision::Adjudicate
    } else if adjudicating {
        PaperDecision::Resume
    } else {
        PaperDecision::Continue
    }
}

/// An empty slot can accept one nominated version. Reads and later commands
/// return the saved winner without emitting another event.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Ok <==> saved is None && requested is Some,
    r matches Ok(v) ==> requested == Some(v) && saved is None,
    r matches Err(previous) ==> previous == saved,
))]
pub(crate) fn paper_selection<T>(saved: Option<T>, requested: Option<T>) -> Result<T, Option<T>> {
    match (saved, requested) {
        (None, Some(version)) => Ok(version),
        (winner, _) => Err(winner),
    }
}

#[cfg(verus_keep_ghost)]
#[path = "../../experiments/paper-review/proof.rs"]
mod paper_consensus_proof;
