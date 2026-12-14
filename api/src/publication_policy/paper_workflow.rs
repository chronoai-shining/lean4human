//! Decisions over normalized inventory, review, moderation and assignment facts.
#[cfg(verus_keep_ghost)]
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

/// Admissions and public projections recognize the exact license supplied by the contributor.
#[cfg_attr(verus_keep_ghost, verus_spec(license => ensures
    license.is_some() == (raw matches Some(s) && s.spec_bytes() == "CC-BY-4.0".spec_bytes()),
    license matches Some(s) ==> s == "CC-BY-4.0",
))]
pub(crate) fn confirmed_content_license(raw: Option<&str>) -> Option<&'static str> {
    let text = raw?;
    let bytes = text.as_bytes();
    let expected = "CC-BY-4.0".as_bytes();
    if bytes.len() != expected.len() {
        return None;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        raw matches Some(s) && s.spec_bytes() == bytes@, expected@ == "CC-BY-4.0".spec_bytes(),
        bytes@.len() == expected@.len(), i <= bytes@.len(),
        forall|k:int| 0 <= k < i ==> #[trigger] bytes@[k] == expected@[k],
        decreases bytes@.len() - i,
    ))]
    while i < bytes.len() {
        if bytes[i] != expected[i] {
            return None;
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(bytes@ == expected@); }
    Some("CC-BY-4.0")
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (nonblank && length <= limit && !disallowed_control)))]
pub(crate) fn text(length: usize, limit: usize, nonblank: bool, disallowed_control: bool) -> bool {
    nonblank && length <= limit && !disallowed_control
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (bytes.len() == 64 &&
    forall|i:int| 0 <= i < bytes.len() ==> (48 <= #[trigger] bytes@[i] <= 57 || 97 <= bytes@[i] <= 102))))]
pub(crate) fn sha256(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        bytes.len() == 64, i <= 64, forall|j:int| 0 <= j < i ==> (48 <= #[trigger] bytes@[j] <= 57 || 97 <= bytes@[j] <= 102),
        decreases 64 - i,
    ))]
    while i < 64 {
        if !((48..=57).contains(&bytes[i]) || (97..=102).contains(&bytes[i])) {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (text && !control && https && host && !credentials)))]
pub(crate) fn source_link(
    text: bool,
    control: bool,
    https: bool,
    host: bool,
    credentials: bool,
) -> bool {
    text && !control && https && host && !credentials
}

/// A pinned source alone identifies code, without establishing which result it proves.
#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(PartialEq))]
pub(crate) enum ExternalEvidence {
    Reference,
    LegacyLean,
    Lean,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is Reference) == !(source && 0 < first <= last),
    (result is LegacyLean) == (source && 0 < first <= last && !declaration),
    (result is Lean) == (source && 0 < first <= last && declaration),
))]
pub(crate) fn external_evidence(
    source: bool,
    first: u32,
    last: u32,
    declaration: bool,
) -> ExternalEvidence {
    if !source || first == 0 || last < first {
        ExternalEvidence::Reference
    } else if declaration {
        ExternalEvidence::Lean
    } else {
        ExternalEvidence::LegacyLean
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (title && hash && 1 <= points <= 512)))]
pub(crate) fn inventory(title: bool, hash: bool, points: usize) -> bool {
    title && hash && (1..=512).contains(&points)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (create == publication && create == proposal)))]
pub(crate) fn creation_material(create: bool, publication: bool, proposal: bool) -> bool {
    create == publication && create == proposal
}

/// Readers can inspect a stored inventory even when one item's evidence cannot
/// be reconstructed. Admission and independent review require the original bytes.
#[derive(Clone, Copy)]
pub(crate) enum MaterialUse {
    Submit,
    Review,
    Read,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    material matches Ok(value) ==> result == Ok::<Option<T>, E>(Some(value)),
    material matches Err(error) ==> (
        ((purpose is Read) ==> result == Ok::<Option<T>, E>(None))
        && (!(purpose is Read) ==> result == Err::<Option<T>, E>(error))
    ),
))]
pub(crate) fn review_material<T, E>(
    purpose: MaterialUse,
    material: Result<T, E>,
) -> Result<Option<T>, E> {
    match material {
        Ok(value) => Ok(Some(value)),
        Err(_) if matches!(purpose, MaterialUse::Read) => Ok(None),
        Err(error) => Err(error),
    }
}

/// A recorded zero is distinct from a round with no execution receipt evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_some() == (points >= 0 && (receipts.is_none() || (receipts matches Some(n) && 0 <= n <= points))),
    result.is_some() ==> result == Some(receipts),
))]
pub(crate) fn overview_receipts(points: i32, receipts: Option<i32>) -> Option<Option<i32>> {
    if points < 0 {
        return None;
    }
    match receipts {
        Some(n) if n < 0 || n > points => None,
        _ => Some(receipts),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (versioned && (public || open_revision))))]
pub(crate) fn comments_public(versioned: bool, public: bool, open_revision: bool) -> bool {
    versioned && (public || open_revision)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (owner || public || comments)))]
pub(crate) fn round_readable(owner: bool, public: bool, comments: bool) -> bool {
    owner || public || comments
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures retained == (changes || (superseded && from_changes))))]
pub(crate) fn retains_change_request(changes: bool, superseded: bool, from_changes: bool) -> bool {
    changes || (superseded && from_changes)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (owner && (changes || returned || blocked))))]
pub(crate) fn private_feedback(owner: bool, changes: bool, returned: bool, blocked: bool) -> bool {
    owner && (changes || returned || blocked)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (versioned && changes)))]
pub(crate) fn public_findings(versioned: bool, changes: bool) -> bool {
    versioned && changes
}

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures
    !uses_setting ==> value == Some(3i32),
    uses_setting ==> (value.is_some() == (stored matches Some(t) && t >= 1)),
    uses_setting && value.is_some() ==> value == stored,
))]
pub(crate) fn threshold(uses_setting: bool, stored: Option<i32>) -> Option<i32> {
    if !uses_setting {
        return Some(3);
    }
    match stored {
        Some(n) if n > 0 => Some(n),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result == Some(true)) == digest_matches,
    (result == Some(false)) == (!digest_matches && !complete && checks == 0),
    result.is_none() == (!digest_matches && (complete || checks > 0)),
))]
pub(crate) fn review_source(digest_matches: bool, complete: bool, checks: usize) -> Option<bool> {
    if digest_matches {
        Some(true)
    } else if !complete && checks == 0 {
        Some(false)
    } else {
        None
    }
}

/// Walk inclusive, sorted page intervals using a wide one-past-the-end cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next >= cursor, next > last as u64, next == cursor || next == last as u64 + 1,
))]
pub(crate) fn page_cursor(cursor: u64, last: u32) -> u64 {
    let after = last as u64 + 1;
    if cursor > after {
        cursor
    } else {
        after
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (frozen && (!publish || root) && (leaf || !has_points)),
))]
pub(crate) fn node_submission(
    frozen: bool,
    publish: bool,
    root: bool,
    leaf: bool,
    has_points: bool,
) -> bool {
    frozen && (!publish || root) && (leaf || !has_points)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (matching && (!complete || !overlap || explained)),
))]
pub(crate) fn node_report(matching: bool, complete: bool, overlap: bool, explained: bool) -> bool {
    matching && (!complete || !overlap || explained)
}

/// The admitted contradiction requires a positive claim on readable material.
/// The caller separately validates the complete report and its live assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(fact => ensures
    fact == (complete && !handback && valid_digest && !digest_matches),
))]
pub(crate) fn complete_digest_conflict(
    complete: bool,
    handback: bool,
    valid_digest: bool,
    digest_matches: bool,
) -> bool {
    complete && !handback && valid_digest && !digest_matches
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum ScientificAttention {
    Dismissed,
    Challenged,
}

/// These outputs describe evidence for human review; neither is a sanction.
#[cfg_attr(verus_keep_ghost, verus_spec(signal => ensures
    (signal matches Some(ScientificAttention::Dismissed)) ==
        (independent_reply && dismissed && own_finding),
    (signal matches Some(ScientificAttention::Challenged)) ==
        (independent_reply && !dismissed && !own_finding && prior_support && same_point),
))]
pub(crate) fn scientific_attention(
    independent_reply: bool,
    dismissed: bool,
    own_finding: bool,
    prior_support: bool,
    same_point: bool,
) -> Option<ScientificAttention> {
    if independent_reply && dismissed && own_finding {
        Some(ScientificAttention::Dismissed)
    } else if independent_reply && !dismissed && !own_finding && prior_support && same_point {
        Some(ScientificAttention::Challenged)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures limit == (bytes > 4 * 1024 * 1024 || submitted as int >= required as int + 5)))]
pub(crate) fn review_budget_exceeded(bytes: usize, submitted: usize, required: usize) -> bool {
    bytes > 4 * 1024 * 1024 || submitted.saturating_sub(required) >= 5
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    first ==> result == next,
    !first ==> (result.is_some() == (old.is_some() && next.is_some())),
    !first ==> (result matches Some(v) ==> (old == Some(v) || next == Some(v)) &&
        (old matches Some(x) ==> v <= x) && (next matches Some(y) ==> v <= y)),
))]
pub(crate) fn earliest_receipt(first: bool, old: Option<i64>, next: Option<i64>) -> Option<i64> {
    if first {
        next
    } else {
        match (old, next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            _ => None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    accepted == (yes >= supports && no >= objections && yes as int + no as int == count),
))]
pub(crate) fn historical_tally(
    supports: i64,
    objections: i64,
    count: i64,
    yes: i32,
    no: i32,
) -> bool {
    i64::from(yes) >= supports
        && i64::from(no) >= objections
        && i64::from(yes) + i64::from(no) == count
}

/// Publish a sample only while the replying generation still holds the lease.
#[cfg_attr(verus_keep_ghost, verus_spec(load => ensures
    load.is_some() == (live && same_owner && reply.is_some()),
    load.is_some() ==> load == reply,
))]
pub(crate) fn dispatch_load<T>(live: bool, same_owner: bool, reply: Option<T>) -> Option<T> {
    if live && same_owner {
        reply
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (pending && same_attempt && same_ticket)))]
pub(crate) fn forget_uncertain(pending: bool, same_attempt: bool, same_ticket: bool) -> bool {
    pending && same_attempt && same_ticket
}

/// An existing uncertain reservation without waiters is reconciled on its next request.
pub(crate) enum QueueAction {
    Full,
    Join,
    Reconcile,
    Start,
}
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    (action is Full) == (match replies { Some(n) => n >= limit, None => accounts >= limit }),
    (action is Start) == (replies.is_none() && accounts < limit),
    (action is Reconcile) == (replies == Some(0usize) && uncertain && limit > 0),
    (action is Join) == (replies matches Some(n) && n < limit && (!uncertain || n > 0)),
))]
pub(crate) fn queue_action(
    replies: Option<usize>,
    uncertain: bool,
    accounts: usize,
    limit: usize,
) -> QueueAction {
    match replies {
        Some(n) if n >= limit => QueueAction::Full,
        Some(0) if uncertain => QueueAction::Reconcile,
        Some(_) => QueueAction::Join,
        None if accounts >= limit => QueueAction::Full,
        None => QueueAction::Start,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (!(previous && same_owner))))]
pub(crate) fn takeover_owner(previous: bool, same_owner: bool) -> bool {
    !previous || !same_owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (readable_final || owner || voter || (reviewable && ticket))))]
pub(crate) fn concern_participant(
    readable_final: bool,
    owner: bool,
    voter: bool,
    reviewable: bool,
    ticket: bool,
) -> bool {
    readable_final || owner || voter || (reviewable && ticket)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (participant && !banned)))]
pub(crate) fn report_concern(participant: bool, banned: bool) -> bool {
    participant && !banned
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (threshold >= 1 && votes == Some(threshold))))]
pub(crate) fn elect(votes: Option<usize>, threshold: usize) -> bool {
    threshold >= 1 && votes == Some(threshold)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (previous.is_none() || (previous == Some(false) && !create))))]
pub(crate) fn statement_available(previous: Option<bool>, create: bool) -> bool {
    match previous {
        None => true,
        Some(prior_creation) => !prior_creation && !create,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == (reason && evidence && if target_required { valid_target == Some(true) } else { valid_target.is_none() }),
))]
pub(crate) fn disposition(
    reason: bool,
    evidence: bool,
    target_required: bool,
    valid_target: Option<bool>,
) -> bool {
    reason
        && evidence
        && if target_required {
            valid_target == Some(true)
        } else {
            valid_target.is_none()
        }
}

/// Only the recorded winner may retire other versions. A pending sweep is
/// durable evidence of a winner projection and must agree with the journal.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    (action == Some(true)) == winner_is_self,
    (action == Some(false)) == (!winner_is_self && !explicit_sweep),
    action.is_none() == (!winner_is_self && explicit_sweep),
))]
pub(crate) fn archive_competitors(winner_is_self: bool, explicit_sweep: bool) -> Option<bool> {
    if winner_is_self {
        Some(true)
    } else if explicit_sweep {
        None
    } else {
        Some(false)
    }
}

pub(crate) enum RoundUpdate {
    Verify,
    Supersede,
    ClearWork,
    Unchanged,
    Invalid,
}

/// A round can be verified only by its own successful election. An elected rival
/// supersedes this round, even if the worker was only reconciling admission.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures
    (update is Verify) == (winner_is_self == Some(true) && selecting),
    (update is Supersede) == (winner_is_self == Some(false)),
    (update is ClearWork) == (winner_is_self.is_none() && recorded && !selecting),
    (update is Unchanged) == (winner_is_self.is_none() && !recorded),
    (update is Invalid) == ((winner_is_self == Some(true) && !selecting)
        || (winner_is_self.is_none() && recorded && selecting)),
))]
pub(crate) fn round_update(
    winner_is_self: Option<bool>,
    selecting: bool,
    recorded: bool,
) -> RoundUpdate {
    match winner_is_self {
        Some(true) if selecting => RoundUpdate::Verify,
        Some(false) => RoundUpdate::Supersede,
        None if !recorded => RoundUpdate::Unchanged,
        None if !selecting => RoundUpdate::ClearWork,
        _ => RoundUpdate::Invalid,
    }
}

#[cfg_attr(not(verus_keep_ghost), derive(Debug))]
pub(crate) enum CommitReceipt<T> {
    Confirmed(T),
    Conflict,
    Unknown,
}

/// A negative read can release a reservation only after a definite write conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures
    receipt matches Ok(Some(task)) ==> outcome == CommitReceipt::Confirmed(task),
    (outcome is Conflict) == (definite_conflict && (receipt matches Ok(None))),
    (outcome is Unknown) == (receipt.is_err() || (!definite_conflict && (receipt matches Ok(None)))),
))]
pub(crate) fn reconcile<T, E>(
    receipt: Result<Option<T>, E>,
    definite_conflict: bool,
) -> CommitReceipt<T> {
    match receipt {
        Ok(Some(task)) => CommitReceipt::Confirmed(task),
        Ok(None) if definite_conflict => CommitReceipt::Conflict,
        _ => CommitReceipt::Unknown,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(authorized => ensures authorized == (standing matches Some(super::assignment::Standing::Normal))))]
pub(crate) fn may_review(standing: Option<super::assignment::Standing>) -> bool {
    matches!(standing, Some(super::assignment::Standing::Normal))
}

/// Resolve credits only for a parent revision with distinct addressed comments.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (requested > 0 && requested == unique && has_parent),
))]
pub(crate) fn addressable_comments(requested: usize, unique: usize, has_parent: bool) -> bool {
    requested > 0 && requested == unique && has_parent
}

/// The previous appeal can be returned only when its original reason matches exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (saved matches Some(reason) && reason@ == submitted@),
))]
pub(crate) fn repeat_appeal(saved: Option<&String>, submitted: String) -> bool {
    match saved {
        Some(reason) => reason.eq(&submitted),
        None => false,
    }
}

/// A reconciliation transport failure preserves a possible prior assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures hold == (reconciling && !forbidden)))]
pub(crate) fn preserve_uncertain(reconciling: bool, forbidden: bool) -> bool {
    reconciling && !forbidden
}

/// Wire protocols are fixed when the paper version is submitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == (if !present { Some(false) } else if current { Some(true) } else { None }),
))]
pub(crate) fn finding_protocol(present: bool, current: bool) -> Option<bool> {
    if !present {
        Some(false)
    } else if current {
        Some(true)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize, utoipa::ToSchema),
    serde(rename_all = "camelCase")
)]
pub(crate) enum FindingVerdict {
    Confirmed,
    Dismissed,
    Insufficient,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Resolution<T> {
    Invalid,
    Pending,
    Dismissed,
    Award(T, T),
}

/// Bind both award recipients to the independent response to this particular finding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is Invalid) == (!independent || !matching_id || !evidence || (handback && !(verdict is Insufficient))),
    (result is Pending) == (independent && matching_id && evidence && verdict is Insufficient),
    (result is Dismissed) == (independent && matching_id && evidence && !handback && verdict is Dismissed),
    (result is Award) == (independent && matching_id && evidence && !handback && verdict is Confirmed),
    result matches Resolution::Award(origin, witness) ==> origin == raiser && witness == reviewer,
))]
pub(crate) fn finding_response<T>(
    raiser: T,
    reviewer: T,
    independent: bool,
    matching_id: bool,
    evidence: bool,
    handback: bool,
    verdict: FindingVerdict,
) -> Resolution<T> {
    if !independent
        || !matching_id
        || !evidence
        || (handback && !matches!(verdict, FindingVerdict::Insufficient))
    {
        return Resolution::Invalid;
    }
    match verdict {
        FindingVerdict::Insufficient => Resolution::Pending,
        FindingVerdict::Dismissed => Resolution::Dismissed,
        FindingVerdict::Confirmed => Resolution::Award(raiser, reviewer),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (!complete && checks == 0 && raised == 0 && coverage && valid_digest),
))]
pub(crate) fn material_handback(
    complete: bool,
    checks: usize,
    raised: usize,
    coverage: bool,
    valid_digest: bool,
) -> bool {
    !complete && checks == 0 && raised == 0 && coverage && valid_digest
}

/// A reviewer can read the source but still lack the material needed to assess all assigned claims.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures
    value == (explicit || (assigned > 0 && !resolved && raised == 0)),
))]
pub(crate) fn material_only(
    explicit: bool,
    assigned: usize,
    resolved: bool,
    raised: usize,
) -> bool {
    explicit || (assigned > 0 && !resolved && raised == 0)
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum FindingBallot {
    Support,
    Confirm,
    Object,
    Handback,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result matches Some(FindingBallot::Confirm)) == (!material && confirmed),
    (result matches Some(FindingBallot::Object)) == (!material && !confirmed && pending),
    (result matches Some(FindingBallot::Support)) == (!material && !confirmed && !pending && supports),
    (result matches Some(FindingBallot::Handback)) == (material && !confirmed),
    result.is_none() == ((material && confirmed) || (!material && !confirmed && !pending && !supports)),
))]
pub(crate) fn finding_ballot(
    material: bool,
    confirmed: bool,
    pending: bool,
    supports: bool,
) -> Option<FindingBallot> {
    use FindingBallot::*;
    if material {
        if confirmed {
            None
        } else {
            Some(Handback)
        }
    } else if confirmed {
        Some(Confirm)
    } else if pending {
        Some(Object)
    } else if supports {
        Some(Support)
    } else {
        None
    }
}

/// A second negative ballot can retire the version only when it confirms a particular
/// open finding. Exhausting the existing review budget returns it without awards.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is ConfirmObjection) == (ballot is Confirm),
    (result is Verify) == (ballot is Support && approvals >= required && !uncertain),
    (result is Adjudicate) == (ballot is Object && !exhausted),
    (result is Return) == ((!(ballot is Confirm) && !(ballot is Support) && exhausted)
        || (ballot is Support && ((approvals >= required && uncertain) || (approvals < required && exhausted)))),
    (result is Resume) == (ballot is Support && approvals < required && !exhausted && adjudicating),
    (result is Continue) == ((ballot is Handback && !exhausted)
        || (ballot is Support && approvals < required && !exhausted && !adjudicating)),
))]
pub(crate) fn finding_decision(
    ballot: FindingBallot,
    adjudicating: bool,
    approvals: usize,
    required: usize,
    uncertain: bool,
    exhausted: bool,
) -> super::PaperDecision {
    use super::PaperDecision;
    match ballot {
        FindingBallot::Confirm => PaperDecision::ConfirmObjection,
        FindingBallot::Support => super::paper_decision(
            true,
            adjudicating,
            approvals,
            required,
            uncertain,
            exhausted,
        ),
        FindingBallot::Object if exhausted => PaperDecision::Return,
        FindingBallot::Handback if exhausted => PaperDecision::Return,
        FindingBallot::Object => PaperDecision::Adjudicate,
        FindingBallot::Handback => PaperDecision::Continue,
    }
}

/// Editorial source kinds that can link a problem to a work without a resolver URL.
#[cfg_attr(not(verus_keep_ghost), derive(serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "kebab-case"))]
pub(crate) enum WorkSourceTag {
    ResearchPaper,
    Arxiv,
    ArxivPreprint,
    ResearchNote,
    DoctoralDissertation,
    DoctoralThesis,
    JournalProblem,
    ResearchDossier,
    ResearchPreregistration,
    Monograph,
    AxiomSystem,
    ProtocolSpecification,
    SystemSpecification,
    Standard,
    TechnicalReport,
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures
    eligible == (source && kind.is_some()),
))]
pub(crate) fn work_source_tag(source: bool, kind: Option<WorkSourceTag>) -> bool {
    source && kind.is_some()
}

/// An identified origin or source of the question can contribute to a work.
/// Later solution references serve a different role.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures
    eligible == (has_work_source && (has_origin || source_role) && !later_solution)
))]
pub(crate) fn work_reference(
    has_work_source: bool,
    has_origin: bool,
    source_role: bool,
    later_solution: bool,
) -> bool {
    has_work_source && (has_origin || source_role) && !later_solution
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (digits && leading_nonzero && 1 <= number_length <= 6)))]
pub(crate) fn rfc_identifier(number_length: usize, digits: bool, leading_nonzero: bool) -> bool {
    digits && leading_nonzero && (1..=6).contains(&number_length)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (digits && 4 <= registry_length <= 9 && has_suffix)
))]
pub(crate) fn doi_identifier(registry_length: usize, digits: bool, has_suffix: bool) -> bool {
    digits && (4..=9).contains(&registry_length) && has_suffix
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (valid_characters && (if archived {
        prefix_length > 0 && number_length == 7
    } else {
        prefix_length == 4 && 4 <= number_length <= 5
    }))
))]
pub(crate) fn arxiv_identifier(
    archived: bool,
    prefix_length: usize,
    number_length: usize,
    valid_characters: bool,
) -> bool {
    valid_characters
        && if archived {
            prefix_length > 0 && number_length == 7
        } else {
            prefix_length == 4 && (4..=5).contains(&number_length)
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    selected == (if canonical.is_some() {canonical.unwrap()} else {local})
))]
pub(crate) fn work_identity<T>(canonical: Option<T>, local: T) -> T {
    canonical.unwrap_or(local)
}
