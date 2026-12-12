//! Decisions shared by HTTP intake, receipt publication and merge reconciliation.
//! Adapters provide observations from the exact registered repository and attempt.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

pub enum Workflow {
    Independent,
    Topic,
    Other,
}

pub enum Event {
    Pull,
    PullTarget,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures eligible <==>
        ((path.is_none() || path matches Some(Workflow::Independent))
            && (event.is_none() || event matches Some(Event::Pull))) ||
        ((path.is_none() || path matches Some(Workflow::Topic))
            && (event.is_none() || event matches Some(Event::PullTarget))),
))]
pub fn possible_workflow(path: Option<Workflow>, event: Option<Event>) -> bool {
    match path {
        Some(Workflow::Independent) => matches!(event, None | Some(Event::Pull)),
        Some(Workflow::Topic) => matches!(event, None | Some(Event::PullTarget)),
        Some(Workflow::Other) => false,
        None => !matches!(event, Some(Event::Other)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(wake =>
    ensures wake <==> completed && (succeeded || skipped || failed) && exact_workflow && pull_target,
))]
pub fn source_review_wakeup(
    completed: bool,
    succeeded: bool,
    skipped: bool,
    failed: bool,
    exact_workflow: bool,
    pull_target: bool,
) -> bool {
    completed && (succeeded || skipped || failed) && exact_workflow && pull_target
}

/// An outer None ignores the event. An inner None reconciles every open PR.
#[cfg_attr(verus_keep_ghost, verus_spec(scope =>
    ensures
        (scope == Some(None::<u64>)) <==> merged,
        (scope == Some(Some(number))) <==> !merged && (opened || (edited && !text_only)),
        scope.is_none() <==> !merged && !opened && (!edited || text_only),
))]
pub fn pull_work_scope(
    merged: bool,
    opened: bool,
    edited: bool,
    text_only: bool,
    number: u64,
) -> Option<Option<u64>> {
    if merged {
        Some(None)
    } else if opened || (edited && !text_only) {
        Some(Some(number))
    } else {
        None
    }
}

pub enum SourceReviewHead {
    Obsolete,
    AwaitingPull,
    Current,
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures
        (outcome matches SourceReviewHead::Obsolete) <==> !event_matches_ref,
        (outcome matches SourceReviewHead::AwaitingPull) <==> event_matches_ref && !pull_matches_ref,
        (outcome matches SourceReviewHead::Current) <==> event_matches_ref && pull_matches_ref,
))]
pub fn source_review_head(event_matches_ref: bool, pull_matches_ref: bool) -> SourceReviewHead {
    match (event_matches_ref, pull_matches_ref) {
        (false, _) => SourceReviewHead::Obsolete,
        (true, false) => SourceReviewHead::AwaitingPull,
        (true, true) => SourceReviewHead::Current,
    }
}

/// Only an identical digest of the previously verified frozen binding and suite can suppress a provider read.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures confirmed <==> stored@ == computed@,
))]
pub fn confirmed_source(stored: &String, computed: &String) -> bool {
    String::eq(stored, computed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (repository == Some(actual_repository) && number == Some(actual_number) && actual_repository > 0 && actual_number > 0),
))]
pub fn attribution_source(
    repository: Option<u64>,
    number: Option<u64>,
    actual_repository: u64,
    actual_number: u64,
) -> bool {
    repository == Some(actual_repository)
        && number == Some(actual_number)
        && actual_repository > 0
        && actual_number > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(at => requires delay >= 0, ensures
    at as int == if now as int + delay as int <= i64::MAX { now as int + delay as int } else { i64::MAX as int },
))]
pub fn attribution_retry_at(now: i64, delay: i64) -> i64 {
    now.checked_add(delay).unwrap_or(i64::MAX)
}

pub enum SourceEvidence {
    Conflict,
    Exact,
    Partial,
    Later,
    Pending,
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures
        (outcome matches SourceEvidence::Conflict) <==> conflict,
        (outcome matches SourceEvidence::Exact) <==> !conflict && current && identity_complete && (topic || file_complete),
        (outcome matches SourceEvidence::Later) <==> !conflict && !current && identity_complete,
        (outcome matches SourceEvidence::Pending) <==> !conflict && !topic && !current && !identity_complete,
        (outcome matches SourceEvidence::Partial) <==> !conflict && (current || topic)
            && (!identity_complete || (!topic && !file_complete)),
))]
pub fn source_evidence(
    topic: bool,
    current: bool,
    identity_complete: bool,
    file_complete: bool,
    conflict: bool,
) -> SourceEvidence {
    if conflict {
        SourceEvidence::Conflict
    } else if current && identity_complete && (topic || file_complete) {
        SourceEvidence::Exact
    } else if !current && identity_complete {
        SourceEvidence::Later
    } else if current || topic {
        SourceEvidence::Partial
    } else {
        SourceEvidence::Pending
    }
}

pub enum Publication {
    Proof,
    Disproof,
    Maintenance,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures
        (outcome matches Publication::Proof) <==> same_attempt && !maintenance && proved && !disproved,
        (outcome matches Publication::Disproof) <==> same_attempt && !maintenance && !proved && disproved,
        (outcome matches Publication::Maintenance) <==> same_attempt && maintenance && topic_binding,
        (outcome matches Publication::Reject) <==> !same_attempt || (maintenance && !topic_binding) ||
            (!maintenance && proved == disproved),
))]
pub fn publication(
    same_attempt: bool,
    maintenance: bool,
    topic_binding: bool,
    proved: bool,
    disproved: bool,
) -> Publication {
    if same_attempt {
        match (maintenance, proved, disproved) {
            (true, _, _) if topic_binding => return Publication::Maintenance,
            (false, true, false) => return Publication::Proof,
            (false, false, true) => return Publication::Disproof,
            _ => {}
        }
    }
    Publication::Reject
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures
        topic ==> (eligible <==> approved_topic_checker),
        !topic ==> (eligible <==> baseline && independent_checker && independent_registry),
))]
pub fn checker_allowed(
    topic: bool,
    baseline: bool,
    approved_topic_checker: bool,
    independent_checker: bool,
    independent_registry: bool,
) -> bool {
    if topic {
        approved_topic_checker
    } else {
        baseline && independent_checker && independent_registry
    }
}

/// A list observation can only exempt an identified first solver's own open main PR.
#[cfg_attr(verus_keep_ghost, verus_spec(skip => ensures skip ==
    (number > 0 && same_repo && open_main && author > 0 && author == owner),
))]
pub fn listed_owner_pull(
    number: u64,
    same_repo: bool,
    open_main: bool,
    author: u64,
    owner: u64,
) -> bool {
    number > 0 && same_repo && open_main && author > 0 && author == owner
}

pub struct Collaborator {
    pub same_user: bool,
    pub write_access: bool,
    pub read_access: bool,
}

pub enum UpdateAccess {
    Allowed,
    ReadPermission,
    Denied,
    Unverified,
}

#[cfg_attr(verus_keep_ghost, verus_spec(access =>
    ensures
        (access matches UpdateAccess::Allowed) <==> first_author ||
            (observation matches Some(p) && p.same_user && p.write_access),
        (access matches UpdateAccess::ReadPermission) <==> !first_author && observation.is_none(),
        (access matches UpdateAccess::Denied) <==> !first_author &&
            (observation matches Some(p) && p.same_user && !p.write_access && p.read_access),
        (access matches UpdateAccess::Unverified) <==> !first_author &&
            (observation matches Some(p) && (!p.same_user || (!p.read_access && !p.write_access))),
))]
pub fn update_access(first_author: bool, observation: Option<Collaborator>) -> UpdateAccess {
    if first_author {
        return UpdateAccess::Allowed;
    }
    match observation {
        None => UpdateAccess::ReadPermission,
        Some(p) if p.same_user && p.write_access => UpdateAccess::Allowed,
        Some(p) if p.same_user && p.read_access => UpdateAccess::Denied,
        Some(_) => UpdateAccess::Unverified,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(direct =>
    ensures direct <==> matches_head && base_is_parent,
))]
pub fn direct_merge_ancestry(matches_head: bool, base_is_parent: bool) -> bool {
    matches_head && base_is_parent
}

#[cfg_attr(verus_keep_ghost, verus_spec(reuse =>
    ensures reuse <==> (observed_repository matches Some(id) && id == repository) && same_sha,
))]
pub fn reuse_merge_commit(
    repository: u64,
    observed_repository: Option<u64>,
    same_sha: bool,
) -> bool {
    matches!(observed_repository, Some(id) if id == repository) && same_sha
}

pub struct MergeTree {
    pub candidate_identity: bool,
    pub base_and_head_parents: bool,
    pub head_identity: bool,
    pub valid_head_tree: bool,
    pub same_tree: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures eligible <==> facts.candidate_identity && facts.base_and_head_parents
        && facts.head_identity && facts.valid_head_tree && facts.same_tree,
))]
pub fn checked_tree(facts: MergeTree) -> bool {
    facts.base_and_head_parents
        && facts.valid_head_tree
        && facts.same_tree
        && facts.candidate_identity
        && facts.head_identity
}

#[cfg_attr(verus_keep_ghost, verus_spec(retry =>
    ensures retry <==> transient && claims < limit && expires_after_lease,
))]
pub fn retry_receipt(transient: bool, claims: i32, limit: i32, expires_after_lease: bool) -> bool {
    claims < limit && expires_after_lease && transient
}

pub enum MergeRecovery {
    Prepare,
    Confirm,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures
        (next matches MergeRecovery::Prepare) <==> !landed && !locked,
        (next matches MergeRecovery::Confirm) <==> landed && (!locked || lock_matches),
        (next matches MergeRecovery::Unknown) <==> locked && (!landed || !lock_matches),
))]
pub fn recover_merge(landed: bool, locked: bool, lock_matches: bool) -> MergeRecovery {
    match (landed, locked) {
        (true, false) => MergeRecovery::Confirm,
        (true, true) if lock_matches => MergeRecovery::Confirm,
        (false, false) => MergeRecovery::Prepare,
        _ => MergeRecovery::Unknown,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(replay => ensures
    replay <==> manual && matches && cooldown_elapsed && !reported && !replayed,
))]
pub fn may_replay_merge(
    manual: bool,
    matches: bool,
    cooldown_elapsed: bool,
    reported: bool,
    replayed: bool,
) -> bool {
    manual && matches && cooldown_elapsed && !reported && !replayed
}

pub enum ProofStep {
    Successful,
    Skipped,
    Pending,
    Failed,
}

pub enum ReceiptJob {
    Proof,
    Maintenance,
    Wait,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(job =>
    ensures
        (job matches ReceiptJob::Proof) <==> step matches ProofStep::Successful,
        (job matches ReceiptJob::Maintenance) <==> (step matches ProofStep::Skipped) && elaborated,
        (job matches ReceiptJob::Wait) <==> step matches ProofStep::Pending,
        (job matches ReceiptJob::Reject) <==> (step matches ProofStep::Failed) || ((step matches ProofStep::Skipped) && !elaborated),
))]
pub fn topic_job(step: ProofStep, elaborated: bool) -> ReceiptJob {
    match step {
        ProofStep::Successful => ReceiptJob::Proof,
        ProofStep::Skipped if elaborated => ReceiptJob::Maintenance,
        ProofStep::Pending => ReceiptJob::Wait,
        _ => ReceiptJob::Reject,
    }
}

pub struct UpstreamSelection {
    pub revision_bound: bool,
    pub imports_library: bool,
    pub has_library_report: bool,
    pub compiled_library_bound: bool,
}

pub enum ProofUpstream {
    Absent,
    Incomplete,
    Selected(UpstreamSelection),
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid <==>
        (exact_environment && upstream matches ProofUpstream::Absent) ||
        (per_run && (upstream matches ProofUpstream::Selected(selection) && selection.revision_bound
            && ((!selection.imports_library && !selection.has_library_report && exact_environment)
            || (selection.imports_library && selection.has_library_report && selection.compiled_library_bound)))),
))]
pub fn proof_environment(per_run: bool, exact_environment: bool, upstream: ProofUpstream) -> bool {
    match upstream {
        ProofUpstream::Absent => exact_environment,
        ProofUpstream::Incomplete => false,
        ProofUpstream::Selected(selection) => {
            per_run
                && selection.revision_bound
                && if selection.imports_library {
                    selection.has_library_report && selection.compiled_library_bound
                } else {
                    !selection.has_library_report && exact_environment
                }
        }
    }
}

/// Normalized facts from the plan, registered target, raw receipt and kernel log.
pub struct KernelReceipt {
    pub target_bound: bool,
    pub solution_bound: bool,
    pub toolchain_bound: bool,
    pub comparator_bound: bool,
    pub sandboxed: bool,
    pub lean_kernel: bool,
    pub nanoda: bool,
    pub log_bound: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid <==> facts.target_bound && facts.solution_bound && facts.toolchain_bound
        && facts.comparator_bound && facts.sandboxed && facts.lean_kernel && facts.nanoda && facts.log_bound,
))]
pub fn kernel_evidence(facts: KernelReceipt) -> bool {
    let checker_agreement = facts.comparator_bound && facts.lean_kernel && facts.nanoda;
    let input_agreement = facts.target_bound && facts.solution_bound && facts.toolchain_bound;
    input_agreement && checker_agreement && facts.sandboxed && facts.log_bound
}

/// A policy-upgrade archive contains its maintenance plan and elaboration. A proof also supplies the kernel log.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == ((maintenance && members == 2) || (!maintenance && members == 3)),
))]
pub(crate) fn receipt_archive_members(maintenance: bool, members: usize) -> bool {
    members == if maintenance { 2 } else { 3 }
}

/// A named artifact entry must be a bounded, non-empty file before the verifier inflates it.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (regular && !symlink && size > 0 && size <= limit),
))]
pub(crate) fn receipt_entry_allowed(regular: bool, symlink: bool, size: u64, limit: u64) -> bool {
    regular && !symlink && size > 0 && size <= limit
}

pub struct RunIdentity {
    pub repository: u64,
    pub run: u64,
    pub attempt: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound =>
    ensures bound <==> expected.repository == actual.repository && expected.run == actual.run
        && expected.attempt == actual.attempt && workflow != 0 && same_slug,
))]
pub fn exact_attempt(
    expected: RunIdentity,
    actual: RunIdentity,
    workflow: u64,
    same_slug: bool,
) -> bool {
    actual.repository == expected.repository
        && actual.run == expected.run
        && actual.attempt == expected.attempt
        && workflow > 0
        && same_slug
}

pub struct PullIdentity {
    pub pull: bool,
    pub target: bool,
    pub source: bool,
    pub author: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid <==> observed.pull && observed.target && observed.source && observed.author,
))]
pub fn bound_pull(observed: PullIdentity) -> bool {
    observed.pull && observed.author && observed.target && observed.source
}

#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures current <==> open && base_matches,
))]
pub fn open_at_base(open: bool, base_matches: bool) -> bool {
    open && base_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures eligible <==> closed && distinct_base && distinct_head,
))]
pub fn landed_candidate(closed: bool, distinct_base: bool, distinct_head: bool) -> bool {
    closed && distinct_base && distinct_head
}

/// The first migration changes the checker. The activation step enables solution updates.
/// Active topics adopt the fork precheck, its verified revision, then per-run upstream resolution.
#[cfg_attr(not(verus_keep_ghost), derive(Debug, PartialEq, Eq))]
#[derive(Clone, Copy)]
pub enum Checker {
    Original,
    Updates,
    Fork,
    VerifiedFork,
    SiteReview,
    RunUpstream,
    ModuleCache,
    OriginalEvent,
    Publication,
    ReleaseCache,
    ReceiptIndex,
    IndexCoverage,
    Diagnostics,
    SharedImage,
    SixHourProof,
    Unknown,
}

/// Revisions admitted as the source of a maintenance archive.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed <==> ((checker matches Checker::Original) || (checker matches Checker::Updates)
        || (checker matches Checker::Fork) || (checker matches Checker::VerifiedFork)
        || (checker matches Checker::SiteReview) || (checker matches Checker::RunUpstream)
        || (checker matches Checker::ModuleCache) || (checker matches Checker::OriginalEvent)
        || (checker matches Checker::Publication) || (checker matches Checker::ReleaseCache)
        || (checker matches Checker::ReceiptIndex) || (checker matches Checker::IndexCoverage) || (checker matches Checker::Diagnostics)
        || (checker matches Checker::SharedImage) || (checker matches Checker::SixHourProof)),
))]
pub fn upgrade_base(checker: Checker) -> bool {
    matches!(
        checker,
        Checker::Original
            | Checker::Updates
            | Checker::Fork
            | Checker::VerifiedFork
            | Checker::SiteReview
            | Checker::RunUpstream
            | Checker::ModuleCache
            | Checker::OriginalEvent
            | Checker::Publication
            | Checker::ReleaseCache
            | Checker::ReceiptIndex
            | Checker::IndexCoverage
            | Checker::Diagnostics
            | Checker::SharedImage
            | Checker::SixHourProof
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures
        (result matches Some(Checker::Original)) <==> prior.is_none() && (base matches Checker::Original) && (next.is_none() || next matches Some(Checker::Updates)),
        (result matches Some(Checker::Updates)) <==> (prior matches Some(Checker::Original)) && (base matches Checker::Updates) && (next.is_none() || next matches Some(Checker::Updates)),
        (result matches Some(Checker::Fork)) <==> (prior.is_none() || prior matches Some(Checker::Updates)) && (base matches Checker::Updates) && (next matches Some(Checker::Fork)),
        (result matches Some(Checker::VerifiedFork)) <==> (prior.is_none() || prior matches Some(Checker::Fork)) && (base matches Checker::Fork) && (next matches Some(Checker::VerifiedFork)),
        (result matches Some(Checker::SiteReview)) <==> (prior.is_none() || prior matches Some(Checker::VerifiedFork)) && (base matches Checker::VerifiedFork) && (next matches Some(Checker::SiteReview)),
        (result matches Some(Checker::RunUpstream)) <==> (((prior.is_none() || prior matches Some(Checker::VerifiedFork)) && (base matches Checker::VerifiedFork)) || ((prior.is_none() || prior matches Some(Checker::SiteReview)) && (base matches Checker::SiteReview))) && (next matches Some(Checker::RunUpstream)),
        (result matches Some(Checker::ModuleCache)) <==> (prior.is_none() || prior matches Some(Checker::RunUpstream)) && (base matches Checker::RunUpstream) && (next matches Some(Checker::ModuleCache)),
        (result matches Some(Checker::OriginalEvent)) <==> (((prior.is_none() || prior matches Some(Checker::RunUpstream)) && (base matches Checker::RunUpstream)) || ((prior.is_none() || prior matches Some(Checker::ModuleCache)) && (base matches Checker::ModuleCache))) && (next matches Some(Checker::OriginalEvent)),
        (result matches Some(Checker::ReleaseCache)) <==> (prior.is_none() || prior matches Some(Checker::Publication)) && (base matches Checker::Publication) && (next matches Some(Checker::ReleaseCache)),
        (result matches Some(Checker::IndexCoverage)) <==> (prior.is_none() || prior matches Some(Checker::ReleaseCache)) && (base matches Checker::ReleaseCache) && (next matches Some(Checker::IndexCoverage)),
        (result matches Some(Checker::Diagnostics)) <==> (prior.is_none() || prior matches Some(Checker::IndexCoverage)) && (base matches Checker::IndexCoverage) && (next matches Some(Checker::Diagnostics)),
        (result matches Some(Checker::SharedImage)) <==> (prior.is_none() || prior matches Some(Checker::Diagnostics)) && (base matches Checker::Diagnostics) && (next matches Some(Checker::SharedImage)),
        (result matches Some(Checker::SixHourProof)) <==> (next matches Some(Checker::SixHourProof)) && (((prior.is_none() || prior matches Some(Checker::SharedImage)) && (base matches Checker::SharedImage)) || (prior.is_none() && (base matches Checker::ReceiptIndex))),
        !(result matches Some(Checker::ReceiptIndex)),
        !(result matches Some(Checker::Publication)),
        !(result matches Some(Checker::Unknown)),
))]
pub fn migration(prior: Option<Checker>, base: Checker, next: Option<Checker>) -> Option<Checker> {
    use Checker::{
        Diagnostics, Fork, IndexCoverage, ModuleCache, Original, OriginalEvent, Publication,
        ReceiptIndex, ReleaseCache, RunUpstream, SharedImage, SiteReview, SixHourProof, Updates,
        VerifiedFork,
    };
    match (prior, base, next) {
        (None, Original, None | Some(Updates)) => Some(Original),
        (Some(Original), Updates, None | Some(Updates)) => Some(Updates),
        (None | Some(Updates), Updates, Some(Fork)) => Some(Fork),
        (None | Some(Fork), Fork, Some(VerifiedFork)) => Some(VerifiedFork),
        (None | Some(VerifiedFork), VerifiedFork, Some(SiteReview)) => Some(SiteReview),
        (None | Some(VerifiedFork), VerifiedFork, Some(RunUpstream)) => Some(RunUpstream),
        (None | Some(SiteReview), SiteReview, Some(RunUpstream)) => Some(RunUpstream),
        (None | Some(RunUpstream), RunUpstream, Some(ModuleCache)) => Some(ModuleCache),
        (None | Some(RunUpstream), RunUpstream, Some(OriginalEvent))
        | (None | Some(ModuleCache), ModuleCache, Some(OriginalEvent)) => Some(OriginalEvent),
        (None | Some(Publication), Publication, Some(ReleaseCache)) => Some(ReleaseCache),
        (None | Some(ReleaseCache), ReleaseCache, Some(IndexCoverage)) => Some(IndexCoverage),
        (None | Some(IndexCoverage), IndexCoverage, Some(Diagnostics)) => Some(Diagnostics),
        (None | Some(Diagnostics), Diagnostics, Some(SharedImage)) => Some(SharedImage),
        (None | Some(SharedImage), SharedImage, Some(SixHourProof))
        | (None, ReceiptIndex, Some(SixHourProof)) => Some(SixHourProof),
        _ => None,
    }
}

pub enum ArtifactEvidence {
    Original,
    Unavailable,
    Mismatch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures
        (result matches ArtifactEvidence::Original) <==> compatible && has_digest && run_bound,
        (result matches ArtifactEvidence::Unavailable) <==>
            ((!compatible && !in_window) || (compatible && (!has_digest || !run_bound) && unique_name)),
        (result matches ArtifactEvidence::Mismatch) <==>
            ((!compatible && in_window) || (compatible && (!has_digest || !run_bound) && !unique_name)),
))]
pub fn original_artifact(
    compatible: bool,
    has_digest: bool,
    run_bound: bool,
    unique_name: bool,
    in_window: bool,
) -> ArtifactEvidence {
    if compatible {
        if has_digest && run_bound {
            ArtifactEvidence::Original
        } else if unique_name {
            ArtifactEvidence::Unavailable
        } else {
            ArtifactEvidence::Mismatch
        }
    } else if in_window {
        ArtifactEvidence::Mismatch
    } else {
        ArtifactEvidence::Unavailable
    }
}

#[cfg(verus_keep_ghost)]
verus! {
    // Concrete cases exercise the input space of the universal contracts.
    fn receipt_and_merge_witnesses() {
        let push = possible_workflow(Some(Workflow::Topic), Some(Event::Other));
        let topic = possible_workflow(Some(Workflow::Topic), Some(Event::PullTarget));
        assert(!push && topic);

        let proved = publication(true, false, true, true, false);
        let disproof = publication(true, false, true, false, true);
        let upgrade = publication(true, true, true, false, false);
        let unknown = publication(true, false, true, false, false);
        assert(proved matches Publication::Proof);
        assert(disproof matches Publication::Disproof);
        assert(upgrade matches Publication::Maintenance);
        assert(unknown matches Publication::Reject);

        let stale = source_evidence(true, false, true, true, false);
        let fork = source_evidence(true, true, true, true, true);
        assert(stale matches SourceEvidence::Later);
        assert(fork matches SourceEvidence::Conflict);

        let upgrade = migration(Some(Checker::Fork), Checker::Fork, Some(Checker::VerifiedFork));
        let skipped = migration(Some(Checker::Updates), Checker::Fork, Some(Checker::VerifiedFork));
        assert(upgrade matches Some(Checker::VerifiedFork));
        assert(skipped.is_none());
        let rolling = migration(Some(Checker::VerifiedFork), Checker::VerifiedFork, Some(Checker::RunUpstream));
        let rollback = migration(Some(Checker::RunUpstream), Checker::RunUpstream, Some(Checker::VerifiedFork));
        assert(rolling matches Some(Checker::RunUpstream));
        assert(rollback.is_none());

        let cache = migration(None, Checker::Publication, Some(Checker::ReleaseCache));
        let replay = migration(Some(Checker::ReleaseCache), Checker::Publication, Some(Checker::ReleaseCache));
        let rollback = migration(None, Checker::ReleaseCache, Some(Checker::Publication));
        assert(cache matches Some(Checker::ReleaseCache));
        assert(replay.is_none());
        assert(rollback.is_none());

        let blocked = recover_merge(false, true, true);
        let confirmed = recover_merge(true, true, true);
        let eligible = recover_merge(false, false, false);
        assert(blocked matches MergeRecovery::Unknown);
        assert(confirmed matches MergeRecovery::Confirm);
        assert(eligible matches MergeRecovery::Prepare);
    }
}

#[derive(Clone, Copy)]
pub enum EvidenceId {
    Git,
    Digest,
    Archived,
    Public(bool),
}

#[cfg(verus_keep_ghost)]
verus! {
    pub open spec fn format_width(form: EvidenceId, n: nat) -> bool {
        match form {
            EvidenceId::Git => n == 40 || n == 64,
            EvidenceId::Digest => n == 64,
            EvidenceId::Archived => 1 <= n <= 20,
            EvidenceId::Public(fits) => fits && 1 <= n <= 20,
        }
    }
    pub open spec fn format_byte(form: EvidenceId, pos: int, b: u8) -> bool {
        match form {
            EvidenceId::Git | EvidenceId::Digest => 48 <= b <= 57 || 97 <= b <= 102,
            _ => 48 <= b <= 57 && (pos != 0 || b != 48),
        }
    }

}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == format_byte(form, i as int, b)))]
fn evidence_byte(form: EvidenceId, i: usize, b: u8) -> bool {
    match form {
        EvidenceId::Git | EvidenceId::Digest => matches!(b,48..=57 | 97..=102),
        _ => (48..=57).contains(&b) && (i != 0 || b != 48),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (format_width(form, s.spec_bytes().len())
        && (forall|i:int| 0 <= i < s.spec_bytes().len() ==> format_byte(form, i, #[trigger] s.spec_bytes()[i]))
    ),
))]
pub fn evidence_id(form: EvidenceId, s: &str) -> bool {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let width = match form {
        EvidenceId::Git => len == 40 || len == 64,
        EvidenceId::Digest => len == 64,
        EvidenceId::Archived => (1..=20).contains(&len),
        EvidenceId::Public(fits) => fits && (1..=20).contains(&len),
    };
    if !width {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= len, len == bytes@.len(), bytes@ == s.spec_bytes(),
        format_width(form, len as nat),
        forall|k:int| 0 <= k < i ==> format_byte(form, k, #[trigger] bytes@[k]),
        decreases len-i,
    ))]
    while i < len {
        if !evidence_byte(form, i, bytes[i]) {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (status == 408 || status == 429 || status == 500
        || status == 502 || status == 503 || status == 504)))]
pub fn temporary_provider_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (https && port == Some(443u16) && !credentials && !fragment && storage_domain)))]
pub fn artifact_host(
    https: bool,
    port: Option<u16>,
    credentials: bool,
    fragment: bool,
    storage_domain: bool,
) -> bool {
    https && port == Some(443u16) && !credentials && !fragment && storage_domain
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (so_far as int + chunk <= limit)))]
pub fn chunk_fits(so_far: usize, chunk: usize, limit: usize) -> bool {
    so_far <= limit && chunk <= limit - so_far
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (id > 0 && !expired && 1 <= size <= limit
    && digest != Some(false) && run != Some(false))))]
pub fn artifact_compatible(
    id: u64,
    expired: bool,
    size: usize,
    limit: usize,
    digest: Option<bool>,
    run: Option<bool>,
) -> bool {
    id != 0
        && !expired
        && (1..=limit).contains(&size)
        && digest.unwrap_or(true)
        && run.unwrap_or(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (source && upstream && suite && artifact && digest && inputs)))]
pub fn receipt_evidence(
    source: bool,
    upstream: bool,
    suite: bool,
    artifact: bool,
    digest: bool,
    inputs: bool,
) -> bool {
    source && upstream && suite && artifact && digest && inputs
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (repo && installation && target && digest && baseline && citation != Some(false))))]
pub fn catalog_receipt(
    repo: bool,
    installation: bool,
    target: bool,
    digest: bool,
    baseline: bool,
    citation: Option<bool>,
) -> bool {
    repo && installation && target && digest && baseline && citation.unwrap_or(true)
}

/// Authorize sharing only immutable bytes for the repository bound to the proof token.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (repository != 0 && token_repository == repository &&
        format_width(EvidenceId::Git, revision.spec_bytes().len()) &&
        (forall|i:int| 0 <= i < revision.spec_bytes().len() ==>
            format_byte(EvidenceId::Git, i, #[trigger] revision.spec_bytes()[i]))),
))]
pub(crate) fn pinned_registry(token_repository: u64, repository: u64, revision: &str) -> bool {
    repository != 0 && token_repository == repository && evidence_id(EvidenceId::Git, revision)
}

/// Keep the original provider error across an actor hop. Unavailable mailboxes
/// leave a retryable receipt, including during a rolling deployment.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures
    out.spec_bytes() == (if reason.spec_bytes() == "github_unavailable".spec_bytes()
        || reason.spec_bytes() == "github_response_too_large".spec_bytes()
        || reason.spec_bytes() == "invalid_github_response".spec_bytes() {
        reason.spec_bytes()
    } else {
        "github_temporarily_unavailable".spec_bytes()
    }),
))]
pub fn registry_read_reason(reason: &str) -> &'static str {
    if same_text(reason, "github_unavailable") {
        "github_unavailable"
    } else if same_text(reason, "github_response_too_large") {
        "github_response_too_large"
    } else if same_text(reason, "invalid_github_response") {
        "invalid_github_response"
    } else {
        "github_temporarily_unavailable"
    }
}

#[cfg(not(verus_keep_ghost))]
pub(crate) const TITLE_ERRATUM: &str = "topic_title_erratum_verified";
#[cfg(not(verus_keep_ghost))]
pub(crate) const POLICY_UPGRADE: &str = "topic_policy_upgrade_verified";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_some() == (raw.spec_bytes() == "topic_title_erratum_verified".spec_bytes() || raw.spec_bytes() == "topic_policy_upgrade_verified".spec_bytes()),
    result matches Some(value) ==> value.spec_bytes() == raw.spec_bytes(),
))]
pub(crate) fn maintenance_verdict(raw: &str) -> Option<&'static str> {
    if same_text(raw, "topic_policy_upgrade_verified") {
        Some("topic_policy_upgrade_verified")
    } else if same_text(raw, "topic_title_erratum_verified") {
        Some("topic_title_erratum_verified")
    } else {
        None
    }
}

/// Compare the complete UTF-8 representation of fixed protocol identifiers.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures matches == (left.spec_bytes() == right.spec_bytes())))]
fn same_text(left: &str, right: &str) -> bool {
    let a = left.as_bytes();
    let b = right.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        a@.len() == b@.len(), i <= a@.len(), a@ == left.spec_bytes(), b@ == right.spec_bytes(),
        forall|k:int| 0 <= k < i ==> #[trigger] a@[k] == b@[k], decreases a@.len()-i,
    ))]
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(a@ == b@); }
    true
}

#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Deserialize, serde::Serialize, utoipa::ToSchema)
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "lowercase"))]
#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(PartialEq, Eq))]
pub(crate) enum ProofVerdict {
    Proved,
    Disproved,
}

#[cfg_attr(verus_keep_ghost, verus_spec(v => ensures
        (v matches Some(ProofVerdict::Proved)) == (value.spec_bytes() == "proved".spec_bytes()),
        (v matches Some(ProofVerdict::Disproved)) == (value.spec_bytes() == "disproved".spec_bytes() && value.spec_bytes() != "proved".spec_bytes()),
    ))]
pub(crate) fn parse_verdict(value: &str) -> Option<ProofVerdict> {
    if same_text(value, "proved") {
        Some(ProofVerdict::Proved)
    } else if same_text(value, "disproved") {
        Some(ProofVerdict::Disproved)
    } else {
        None
    }
}

impl ProofVerdict {
    #[cfg_attr(verus_keep_ghost, verus_spec(s => ensures
        s == if self is Proved { "proved" } else { "disproved" },
    ))]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Proved => "proved",
            Self::Disproved => "disproved",
        }
    }
}

#[cfg_attr(
    not(verus_keep_ghost),
    derive(Clone, Default, serde::Deserialize, serde::Serialize, utoipa::ToSchema)
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "camelCase"))]
pub(crate) struct ProofHonorsTotals {
    pub(crate) accepted_solutions: u64,
    pub(crate) formalizations: u64,
    pub(crate) open_resolutions: u64,
    pub(crate) uncategorized: u64,
    pub(crate) other_source_forms: u64,
    pub(crate) proved: u64,
    pub(crate) disproved: u64,
}

impl ProofHonorsTotals {
    /// Increment a single board bucket, its explicit-other subset and its verdict together.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        result.is_some() == (self.accepted_solutions < u64::MAX &&
            (!formal || self.formalizations < u64::MAX) &&
            (formal || !open || self.open_resolutions < u64::MAX) &&
            (formal || open || self.uncategorized < u64::MAX) &&
            (formal || open || !other || self.other_source_forms < u64::MAX) &&
            ((verdict is Disproved) || self.proved < u64::MAX) &&
            ((verdict is Proved) || self.disproved < u64::MAX)),
        result matches Some(next) ==> (
            next.accepted_solutions as int == self.accepted_solutions as int + 1 &&
            next.formalizations as int == self.formalizations as int + if formal { 1int } else { 0int } &&
            next.open_resolutions as int == self.open_resolutions as int + if !formal && open { 1int } else { 0int } &&
            next.uncategorized as int == self.uncategorized as int + if !formal && !open { 1int } else { 0int } &&
            next.other_source_forms as int == self.other_source_forms as int + if !formal && !open && other { 1int } else { 0int } &&
            next.proved as int == self.proved as int + if verdict is Proved { 1int } else { 0int } &&
            next.disproved as int == self.disproved as int + if verdict is Disproved { 1int } else { 0int }),
        result matches Some(next) ==> (
            (self.formalizations as int + self.open_resolutions + self.uncategorized == self.accepted_solutions
                ==> next.formalizations as int + next.open_resolutions + next.uncategorized == next.accepted_solutions) &&
            (self.other_source_forms <= self.uncategorized ==> next.other_source_forms <= next.uncategorized) &&
            (self.proved as int + self.disproved == self.accepted_solutions
                ==> next.proved as int + next.disproved == next.accepted_solutions)),
    ))]
    pub(crate) fn checked_add(
        &self,
        formal: bool,
        open: bool,
        other: bool,
        verdict: ProofVerdict,
    ) -> Option<Self> {
        Some(Self {
            accepted_solutions: self.accepted_solutions.checked_add(1)?,
            formalizations: self.formalizations.checked_add(formal as u64)?,
            open_resolutions: self
                .open_resolutions
                .checked_add((!formal && open) as u64)?,
            uncategorized: self.uncategorized.checked_add((!formal && !open) as u64)?,
            other_source_forms: self
                .other_source_forms
                .checked_add((!formal && !open && other) as u64)?,
            proved: self
                .proved
                .checked_add(matches!(verdict, ProofVerdict::Proved) as u64)?,
            disproved: self
                .disproved
                .checked_add(matches!(verdict, ProofVerdict::Disproved) as u64)?,
        })
    }
}

/// A signed completion may reach the inbox before its REST representation is complete.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_ok() == (completed && success == Some(true)),
    result matches Err(reason) ==> reason.spec_bytes() == (
        if (completed && success.is_none()) || (!completed && active) {
            "run_completion_pending".spec_bytes()
        } else {
            "run_not_successful".spec_bytes()
        }),
))]
pub(crate) fn run_completion(
    completed: bool,
    active: bool,
    success: Option<bool>,
) -> Result<(), &'static str> {
    if completed && success == Some(true) {
        Ok(())
    } else if (completed && success.is_none()) || (!completed && active) {
        Err("run_completion_pending")
    } else {
        Err("run_not_successful")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (reason.spec_bytes() == "installation_read_temporarily_unavailable".spec_bytes()
    || reason.spec_bytes() == "github_temporarily_unavailable".spec_bytes()
    || reason.spec_bytes() == "run_completion_pending".spec_bytes()
    || reason.spec_bytes() == "workflow_source_pending".spec_bytes()
    || reason.spec_bytes() == "artifact_upload_pending".spec_bytes()
    || reason.spec_bytes() == "artifact_unavailable".spec_bytes()
    || reason.spec_bytes() == "main_activity_pending".spec_bytes()
    || reason.spec_bytes() == "merge_candidate_pending".spec_bytes()
    || reason.spec_bytes() == "proof_merge_in_progress".spec_bytes()
    || reason.spec_bytes() == "proof_merge_outcome_unknown".spec_bytes()
    || reason.spec_bytes() == "proof_merge_checks_pending".spec_bytes()),))]
pub(crate) fn retryable(reason: &str) -> bool {
    same_text(reason, "installation_read_temporarily_unavailable")
        || same_text(reason, "github_temporarily_unavailable")
        || same_text(reason, "run_completion_pending")
        || same_text(reason, "workflow_source_pending")
        || same_text(reason, "artifact_upload_pending")
        || same_text(reason, "artifact_unavailable")
        || same_text(reason, "main_activity_pending")
        || same_text(reason, "merge_candidate_pending")
        || same_text(reason, "proof_merge_in_progress")
        || same_text(reason, "proof_merge_outcome_unknown")
        || same_text(reason, "proof_merge_checks_pending")
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (independent && pull)))]
pub fn capture_source(independent: bool, pull: bool) -> bool {
    independent && pull
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (topic && target)))]
pub fn topic_workflow(topic: bool, target: bool) -> bool {
    topic && target
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (base_matches && merge_base_matches && complete)))]
pub fn upgrade_trees(base_matches: bool, merge_base_matches: bool, complete: bool) -> bool {
    base_matches && merge_base_matches && complete
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (count == expected && entries_match)))]
pub fn upgrade_paths(count: usize, expected: usize, entries_match: bool) -> bool {
    count == expected && entries_match
}

/// Lean4Human #1146 authorizes one workflow addition on each reviewed topic base.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (author == 1593871 && unchanged_registry &&
        ((repository == 1490286082 && checker == Checker::SharedImage
            && slug.spec_bytes() == "lean4human/L4H-20261209-181838-768B-ZhangQubitIncompatibilityProbability".spec_bytes()
            && base.spec_bytes() == "b1ee45d43505759c1f39535599ea7571e402cad1".spec_bytes())
        || (repository == 1489909462 && checker == Checker::IndexCoverage
            && slug.spec_bytes() == "lean4human/L4H-20261209-130900-16B6-TaHoangNguyenFerrersStability".spec_bytes()
            && base.spec_bytes() == "b8055628fe67b645a262595f353565d67fd97cba".spec_bytes()))),
))]
pub(crate) fn recovery_install(
    repository: u64,
    slug: &str,
    base: &str,
    checker: Checker,
    author: u64,
    unchanged_registry: bool,
) -> bool {
    author == 1593871
        && unchanged_registry
        && match (repository, checker) {
            (1490286082, Checker::SharedImage) => {
                same_text(
                    slug,
                    "lean4human/L4H-20261209-181838-768B-ZhangQubitIncompatibilityProbability",
                ) && same_text(base, "b1ee45d43505759c1f39535599ea7571e402cad1")
            }
            (1489909462, Checker::IndexCoverage) => {
                same_text(
                    slug,
                    "lean4human/L4H-20261209-130900-16B6-TaHoangNguyenFerrersStability",
                ) && same_text(base, "b8055628fe67b645a262595f353565d67fd97cba")
            }
            _ => false,
        }
}

/// SHA-256 of Mathesis #307's workflow rendered with its reviewed merge SHA.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (digest.spec_bytes() == "6331877bb95238d60c25434cf7f9e2a569fd576377ff5d748dc0df33e181d19b".spec_bytes()),
))]
pub(crate) fn recovery_workflow_digest(digest: &str) -> bool {
    same_text(
        digest,
        "6331877bb95238d60c25434cf7f9e2a569fd576377ff5d748dc0df33e181d19b",
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (checker == Checker::OriginalEvent || checker == Checker::Publication || checker == Checker::SixHourProof)
))]
pub fn managed_template_checker(checker: Checker) -> bool {
    matches!(
        checker,
        Checker::OriginalEvent | Checker::Publication | Checker::SixHourProof
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == ((checker == Checker::OriginalEvent || checker == Checker::Publication || checker == Checker::SixHourProof)
        && release_valid && next_matches && prior_matches)
))]
pub fn managed_template_receipt(
    checker: Checker,
    release_valid: bool,
    next_matches: bool,
    prior_matches: bool,
) -> bool {
    managed_template_checker(checker) && release_valid && next_matches && prior_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(accept => ensures
    accept == (paths_match && filemap_matches)
))]
pub fn managed_snapshot(paths_match: bool, filemap_matches: bool) -> bool {
    paths_match && filemap_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    remaining == 0 ==> next.is_none(),
    remaining > 0 ==> next == Some((remaining - 1) as u8),
))]
pub fn spend_official_request(remaining: u8) -> Option<u8> {
    if remaining == 0 {
        None
    } else {
        Some(remaining - 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (publication && expected_path && absent_in_template_base && regular && installed)
))]
pub fn managed_file_addition(
    publication: bool,
    expected_path: bool,
    absent_in_template_base: bool,
    regular: bool,
    installed: bool,
) -> bool {
    publication && expected_path && absent_in_template_base && regular && installed
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (source && old_blob && new_blob && same_mode && regular && installed)))]
pub fn managed_file(
    source: bool,
    old_blob: bool,
    new_blob: bool,
    same_mode: bool,
    regular: bool,
    installed: bool,
) -> bool {
    source && old_blob && new_blob && same_mode && regular && installed
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (changed && complete)))]
pub fn managed_release(changed: bool, complete: bool) -> bool {
    changed && complete
}

pub enum VersionLine {
    Preserve,
    Replace,
    Duplicate,
}
#[cfg_attr(verus_keep_ghost, verus_spec(line => ensures
    (line is Preserve) == (!template || !assignment), (line is Replace) == (template && assignment && !changed),
    (line is Duplicate) == (template && assignment && changed),
))]
pub fn version_line(template: bool, assignment: bool, changed: bool) -> VersionLine {
    if !template || !assignment {
        VersionLine::Preserve
    } else if changed {
        VersionLine::Duplicate
    } else {
        VersionLine::Replace
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (unchanged || managed)))]
pub fn manifest_entry(unchanged: bool, managed: bool) -> bool {
    unchanged || managed
}

/// A webhook byte is interpreted as JSON structure only outside a quoted string.
#[derive(Clone, Copy)]
pub struct Nesting {
    pub depth: usize,
    pub quoted: bool,
    pub escaped: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next.is_none() == (!state.quoted && (((b == 123 || b == 91) && state.depth >= limit)
        || ((b == 125 || b == 93) && state.depth == 0))),
    next matches Some(n) ==> n.depth as int == state.depth as int +
        if !state.quoted && (b == 123 || b == 91) { 1 } else if !state.quoted && (b == 125 || b == 93) { -1 } else { 0 },
    next matches Some(n) ==> n.quoted == (if state.quoted { state.escaped || b != 34 } else { b == 34 }),
    next matches Some(n) ==> n.escaped == (state.quoted && !state.escaped && b == 92),
))]
pub fn nesting(state: Nesting, b: u8, limit: usize) -> Option<Nesting> {
    let mut depth = state.depth;
    if !state.quoted {
        if b == 123 || b == 91 {
            if depth >= limit {
                return None;
            }
            depth += 1;
        } else if b == 125 || b == 93 {
            if depth == 0 {
                return None;
            }
            depth -= 1;
        }
    }
    Some(Nesting {
        depth,
        quoted: if state.quoted {
            state.escaped || b != 34
        } else {
            b == 34
        },
        escaped: state.quoted && !state.escaped && b == 92,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (path && repo &&
    (url_absent || pinned || (allow_unpinned && has_reference)))))]
pub fn source_file(
    path: bool,
    repo: bool,
    url_absent: bool,
    pinned: bool,
    allow_unpinned: bool,
    has_reference: bool,
) -> bool {
    path && repo && (url_absent || pinned || (allow_unpinned && has_reference))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == ((legacy && known_release && original_checker)
    || (topic && workflow_sha && registered_checker))))]
pub fn trusted_workflow(
    legacy: bool,
    topic: bool,
    known_release: bool,
    original_checker: bool,
    workflow_sha: bool,
    registered_checker: bool,
) -> bool {
    (legacy && known_release && original_checker) || (topic && workflow_sha && registered_checker)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (missing || (valid_sha && resolves))))]
pub fn receipt_upstream(missing: bool, valid_sha: bool, resolves: bool) -> bool {
    missing || (valid_sha && resolves)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (!already_accepted && verified_verdict)))]
pub fn record_first(already_accepted: bool, verified_verdict: bool) -> bool {
    !already_accepted && verified_verdict
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (actual == expected)))]
pub fn upload_position(actual: u64, expected: u64) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (count == 1)))]
pub fn unique_artifact(count: usize) -> bool {
    count == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (name_matches && unique)))]
pub fn artifact_name(name_matches: bool, unique: bool) -> bool {
    name_matches && unique
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (reason.spec_bytes() == "github_temporarily_unavailable".spec_bytes()
    || reason.spec_bytes() == "repository_permission_unverified".spec_bytes() || reason.spec_bytes() == "proof_merge_provider_unavailable".spec_bytes())))]
pub fn merge_unavailable(reason: &str) -> bool {
    same_text(reason, "github_temporarily_unavailable")
        || same_text(reason, "repository_permission_unverified")
        || same_text(reason, "proof_merge_provider_unavailable")
}

pub enum RegistryChange {
    Advance,
    EnableUpdates,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(updated => ensures
    (updated is EnableUpdates) == (base == Checker::Updates && (flag_absent || flag_disabled)),
    (updated is Advance) == ((base == Checker::Original && flag_absent)
        || (base != Checker::Original && !(base == Checker::Updates && (flag_absent || flag_disabled))
            && flag_enabled && admitted_next)),
))]
pub fn registry_change(
    base: Checker,
    flag_absent: bool,
    flag_disabled: bool,
    flag_enabled: bool,
    admitted_next: bool,
) -> RegistryChange {
    if matches!(base, Checker::Updates) && (flag_absent || flag_disabled) {
        RegistryChange::EnableUpdates
    } else if (matches!(base, Checker::Original) && flag_absent)
        || (!matches!(base, Checker::Original) && flag_enabled && admitted_next)
    {
        RegistryChange::Advance
    } else {
        RegistryChange::Reject
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize))]
pub(crate) struct ReceiptStatus {
    pub(crate) status: &'static str,
    #[cfg_attr(not(verus_keep_ghost), serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) reason: Option<&'static str>,
    #[cfg_attr(not(verus_keep_ghost), serde(skip))]
    pub(crate) merge_pending: bool,
}
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        result.status == (if verdict is Proved { "proved" } else { "disproved" }),
        result.reason.is_none(), !result.merge_pending))]
pub(crate) fn verified_receipt(verdict: ProofVerdict) -> ReceiptStatus {
    ReceiptStatus {
        status: verdict.as_str(),
        reason: None,
        merge_pending: false,
    }
}
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        result.status == "unverified", result.reason == Some(reason), !result.merge_pending))]
pub(crate) fn pending_receipt(reason: &'static str) -> ReceiptStatus {
    ReceiptStatus {
        status: "unverified",
        reason: Some(reason),
        merge_pending: false,
    }
}
