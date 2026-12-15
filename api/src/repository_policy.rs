#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;

#[cfg_attr(verus_keep_ghost, verus_spec)]
pub const MAX_ID_BYTES: usize = 100;
// The prefix L4H-YYYYMMDD-HHMMSS-- uses 21 bytes. The longest collision suffix uses 16.
#[cfg_attr(verus_keep_ghost, verus_spec)]
pub const MAX_SLUG_BYTES: usize = MAX_ID_BYTES - 21 - 16;

/// Only the portal's recorded, merged admission is known not to be a solution.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (
    admission > 0 && number == admission && merged && same_repository && !more
)))]
pub(crate) fn only_admission(
    admission: u64,
    number: u64,
    merged: bool,
    same_repository: bool,
    more: bool,
) -> bool {
    admission > 0 && number == admission && merged && same_repository && !more
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (
    administrator && same_version && same_repository && (ready || awaiting_input)
)))]
pub(crate) fn may_archive(
    administrator: bool,
    same_version: bool,
    same_repository: bool,
    ready: bool,
    awaiting_input: bool,
) -> bool {
    administrator && same_version && same_repository && (ready || awaiting_input)
}

/// An administrator diagnoses the cause. GitHub must confirm the current failed
/// attempt on the exact submission and no other pending or landed change.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (
    registered_base && failed_pull && current_run && !competing
)))]
pub(crate) fn template_blocked(
    registered_base: bool,
    failed_pull: bool,
    current_run: bool,
    competing: bool,
) -> bool {
    registered_base && failed_pull && current_run && !competing
}

/// Only the public statement, assumptions, Lean source and typed reference URL
/// have non-prose grammars. Other fields, including new metadata, default to prose.
#[derive(Clone, Copy)]
pub(crate) enum PublicationTextLocation {
    Document,
    Correction,
    Translation,
    Reference,
    Other,
}

#[derive(Clone, Copy)]
pub(crate) enum PublicationTextKey {
    Statement,
    Assumptions,
    LeanStatement,
    Url,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(exempt => ensures exempt == (
    ((location is Document || location is Translation) && (key is Statement || key is Assumptions))
    || ((location is Document || location is Correction) && key is LeanStatement) || (location is Reference && key is Url)
)))]
pub(crate) fn non_prose_publication_field(
    location: PublicationTextLocation,
    key: PublicationTextKey,
) -> bool {
    use PublicationTextKey::*;
    use PublicationTextLocation::*;
    matches!(
        (location, key),
        (Document | Translation, Statement | Assumptions)
            | (Document | Correction, LeanStatement)
            | (Reference, Url)
    )
}

/// Only explicit user requests may delegate read-only repository operations.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (authorized && person && supported && !service),
))]
pub(crate) fn delegated_caller(
    authorized: bool,
    person: bool,
    supported: bool,
    service: bool,
) -> bool {
    authorized && person && supported && !service
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum ReadRoute {
    Unscoped,
    NotGet,
    Unsupported,
    Eligible,
}

/// Resolve the request before touching a personal grant, including renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures
    (route is Unscoped) == !scoped,
    (route is NotGet) == (scoped && !get),
    (route is Unsupported) == (scoped && get && !public_resource),
    (route is Eligible) == (scoped && get && public_resource),
))]
pub(crate) fn delegate_read(scoped: bool, get: bool, public_resource: bool) -> ReadRoute {
    if !scoped {
        ReadRoute::Unscoped
    } else if !get {
        ReadRoute::NotGet
    } else if !public_resource {
        ReadRoute::Unsupported
    } else {
        ReadRoute::Eligible
    }
}

/// Only the named, immutable target-file reader has public visibility evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (named && scoped && owner && !private && public_visibility && pinned && safe_path),
))]
pub(crate) fn public_contents(
    named: bool,
    scoped: bool,
    owner: bool,
    private: bool,
    public_visibility: bool,
    pinned: bool,
    safe_path: bool,
) -> bool {
    named && scoped && owner && !private && public_visibility && pinned && safe_path
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (now < expires && !paused),
))]
pub(crate) fn live_grant(now: u64, expires: u64, paused: bool) -> bool {
    now < expires && !paused
}

/// A secondary throttle or an unrelated upstream failure is never retried as the installation.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!retry_after && (status == 401 || status == 404 ||
        ((status == 403 || status == 429) && exhausted && primary))),
))]
pub(crate) fn installation_fallback(
    status: u16,
    exhausted: bool,
    retry_after: bool,
    primary: bool,
) -> bool {
    !retry_after
        && (status == 401
            || status == 404
            || ((status == 403 || status == 429) && exhausted && primary))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (remaining_zero && now < reset && reset as int <= now as int + 7200),
))]
pub(crate) fn personal_pause(remaining_zero: bool, now: u64, reset: u64) -> bool {
    remaining_zero && reset > now && reset - now <= 7200
}

/// Do not convert an ambiguous denial or a secondary limit into an identity switch on the next read.
#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures
    pause == (exhausted && ((200 <= status && status < 300) || status == 304
        || ((status == 403 || status == 429) && primary))),
))]
pub(crate) fn remember_personal_pause(status: u16, exhausted: bool, primary: bool) -> bool {
    exhausted
        && ((200 <= status && status < 300)
            || status == 304
            || ((status == 403 || status == 429) && primary))
}

#[derive(Clone, Copy)]
pub(crate) enum IdentifierField {
    Decimal,
    UpperHex,
    LowerHex,
    Component,
    Phrase,
    NewPhrase,
}

#[cfg(verus_keep_ghost)]
verus! {
    spec fn letter(c: u8) -> bool { 65 <= c <= 90 || 97 <= c <= 122 }
    spec fn permitted_byte(bytes: Seq<u8>, field: IdentifierField, i: int) -> bool {
        let c = bytes[i];
        match field {
            IdentifierField::Decimal => 48 <= c <= 57,
            IdentifierField::UpperHex => 48 <= c <= 57 || 65 <= c <= 70,
            IdentifierField::LowerHex => 48 <= c <= 57 || 97 <= c <= 102,
            IdentifierField::Component => letter(c) || 48 <= c <= 57 || c == 46 || c == 95 || c == 45,
            IdentifierField::NewPhrase => 65 <= c <= 90 || (i > 0 && (letter(c) || 48 <= c <= 57)),
            IdentifierField::Phrase => 48 <= c <= 57 || letter(c) ||
                (c == 45 && i > 0 && i + 1 < bytes.len() && bytes[i-1] != 45)
        }
    }
}

/// The phrase has at least one letter, with nonempty alphanumeric words separated by hyphens.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == ((forall|i: int| 0 <= i < bytes.len() ==> permitted_byte(bytes@, field, i))
        && (field is Phrase ==> exists|i: int| 0 <= i < bytes.len() && letter(#[trigger] bytes@[i]))),
))]
pub(crate) fn identifier_field(bytes: &[u8], field: IdentifierField) -> bool {
    let mut i = 0;
    let mut has_letter = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len(),
            forall|j: int| 0 <= j < i ==> permitted_byte(bytes@, field, j),
            has_letter == (exists|j: int| 0 <= j < i && letter(#[trigger] bytes@[j])),
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        let c = bytes[i];
        let digit = matches!(c, 48..=57);
        let upper = matches!(c, 65..=90);
        let alpha = upper || matches!(c, 97..=122);
        let valid = match field {
            IdentifierField::Decimal => digit,
            IdentifierField::UpperHex => digit || matches!(c, 65..=70),
            IdentifierField::LowerHex => digit || matches!(c, 97..=102),
            IdentifierField::Component => alpha || digit || matches!(c, 46 | 95 | 45),
            IdentifierField::NewPhrase => upper || (i > 0 && (alpha || digit)),
            IdentifierField::Phrase => {
                digit || alpha || (c == 45 && i > 0 && i + 1 < bytes.len() && bytes[i - 1] != 45)
            }
        };
        if !valid {
            #[cfg(verus_keep_ghost)]
            proof! {assert(!permitted_byte(bytes@,field,i as int));}
            return false;
        }
        has_letter = has_letter || alpha;
        i += 1;
    }
    !matches!(field, IdentifierField::Phrase) || has_letter
}

/// The English phrase of a newly allocated repository starts with an ASCII capital.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (1 <= slug.spec_bytes().len() <= MAX_SLUG_BYTES
        && forall|i:int| 0 <= i < slug.spec_bytes().len()
            ==> permitted_byte(slug.spec_bytes(), IdentifierField::NewPhrase, i)),
))]
pub(crate) fn valid_new_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_SLUG_BYTES
        && identifier_field(bytes, IdentifierField::NewPhrase)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (size <= maximum && valid_phrase),
))]
pub(crate) fn bounded_phrase(size: usize, maximum: usize, valid_phrase: bool) -> bool {
    size <= maximum && valid_phrase
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (date && time && width && hex && phrase),
))]
pub(crate) fn assignable_identifier(
    date: bool,
    time: bool,
    width: bool,
    hex: bool,
    phrase: bool,
) -> bool {
    date && time && width && hex && phrase
}

#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures
    wait == (if deadline as int - now < 1_000 { 1_000int }
        else if deadline as int - now > 3_600_000 { 3_600_000int } else { deadline as int - now }),
))]
pub(crate) fn publisher_wait_ms(deadline: i64, now: i64) -> u64 {
    match deadline as i128 - now as i128 {
        ..1_000 => 1_000,
        1_000..=3_600_000 => (deadline as i128 - now as i128) as u64,
        _ => 3_600_000,
    }
}

/// Reuse an installation grant only while more than five minutes remain until GitHub's absolute deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (expiry matches Some(at) && at as int - now as int > 300),
))]
pub(crate) fn reusable_installation_token(expiry: Option<i64>, now: i64) -> bool {
    match expiry {
        Some(at) => at as i128 - now as i128 > 300,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(evict => ensures
    evict == (status == 401 || ((status == 403 || status == 200) && permission_denied)),
))]
pub(crate) fn reject_installation_token(status: u16, permission_denied: bool) -> bool {
    status == 401 || ((status == 403 || status == 200) && permission_denied)
}

/// Only the elected worker or an explicit request may claim a due root probe.
/// A failed root checkpoint with a scheduling record needs explicit operator recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures
    wait == (scheduled && ((failed && automatic) || (!failed && due > now))),
))]
pub(crate) fn hold_initial_probe(
    scheduled: bool,
    failed: bool,
    automatic: bool,
    due: i64,
    now: i64,
) -> bool {
    scheduled && ((failed && automatic) || (!failed && due > now))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (repository && head_repository && workflow && head && branch && pull_target),
))]
pub(crate) fn maintenance_run_matches(
    repository: bool,
    head_repository: bool,
    workflow: bool,
    head: bool,
    branch: bool,
    pull_target: bool,
) -> bool {
    repository && head_repository && workflow && head && branch && pull_target
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (review && repository)))]
pub(crate) fn review_wait_registration(review: bool, repository: bool) -> bool {
    review && repository
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    same == (registered && saved_pull == pull && base && head),
))]
pub(crate) fn review_wait_candidate(
    registered: bool,
    saved_pull: i64,
    pull: i64,
    base: bool,
    head: bool,
) -> bool {
    registered && saved_pull == pull && base && head
}

/// Ordinary paper delivery waits for a bound review. Callbacks and explicit recovery may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures
    hold == (paper_delivery && same_review),
))]
pub(crate) fn hold_review_wait(paper_delivery: bool, same_review: bool) -> bool {
    paper_delivery && same_review
}

/// Only an event for a bound review can be discarded from the durable inbox using local state.
#[cfg_attr(verus_keep_ghost, verus_spec(skip => ensures
    skip == (review_event && bound && (!same_head || processed)),
))]
pub(crate) fn skip_review_event(
    review_event: bool,
    bound: bool,
    same_head: bool,
    processed: bool,
) -> bool {
    review_event && bound && (!same_head || processed)
}

/// A confirmed root-read conflict gets three further scheduled probes. Other failures end the attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    (next == Some(1u8)) == (status == Some(409u16) && previous == 0),
    (next == Some(2u8)) == (status == Some(409u16) && previous == 1),
    (next == Some(3u8)) == (status == Some(409u16) && previous == 2),
    next.is_none() == (status != Some(409u16) || previous >= 3),
))]
pub(crate) fn next_initial_probe(status: Option<u16>, previous: u8) -> Option<u8> {
    match (status, previous) {
        (Some(409), 0..=2) => Some(previous + 1),
        _ => None,
    }
}

/// Readback after an expected-head write stays within its eight-second budget.
#[cfg_attr(verus_keep_ghost, verus_spec(offset => ensures
    (offset == Some(3_500u64)) == (pending && retry == 0),
    (offset == Some(5_250u64)) == (pending && retry == 1),
    (offset == Some(6_800u64)) == (pending && retry == 2),
    offset.is_none() == (!pending || retry >= 3),
))]
pub(crate) fn branch_visibility_retry_offset_ms(pending: bool, retry: u8) -> Option<u64> {
    match (pending, retry) {
        (true, 0) => Some(3_500),
        (true, 1) => Some(5_250),
        (true, 2) => Some(6_800),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures
    confirmed == (distinct_write && advanced && includes_write),
))]
pub(crate) fn target_commit_confirmed(
    distinct_write: bool,
    advanced: bool,
    includes_write: bool,
) -> bool {
    distinct_write && advanced && includes_write
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures
    status == if update { 200u16 } else { 201u16 },
))]
pub(crate) fn problem_input_status(update: bool) -> u16 {
    if update {
        200
    } else {
        201
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures
    confirmed == (regular_file && exact_path && exact_blob && single_expected_parent
        && valid_commit && distinct_commit),
))]
pub(crate) fn problem_input_confirmed(
    regular_file: bool,
    exact_path: bool,
    exact_blob: bool,
    single_expected_parent: bool,
    valid_commit: bool,
    distinct_commit: bool,
) -> bool {
    regular_file
        && exact_path
        && exact_blob
        && single_expected_parent
        && valid_commit
        && distinct_commit
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (bot && login && ((staging && id == 366727284) || (!staging && id == 363727369))),
))]
pub(crate) fn problem_input_author(id: u64, bot: bool, login: bool, staging: bool) -> bool {
    bot && login && id == if staging { 366727284 } else { 363727369 }
}

#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures
    required == (id == 41_898_282 || actions_login || generated_message),
))]
pub(crate) fn requires_input_author(id: u64, actions_login: bool, generated_message: bool) -> bool {
    id == 41_898_282 || actions_login || generated_message
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result == Some(true)) == (workflow && script && declared && supported),
    (result == Some(false)) == (!workflow && !script && !declared),
    result.is_none() == ((workflow || script || declared) && !(workflow && script && declared && supported)),
))]
pub(crate) fn problem_input_template(
    workflow: bool,
    script: bool,
    declared: bool,
    supported: bool,
) -> Option<bool> {
    if !workflow && !script && !declared {
        Some(false)
    } else if workflow && script && declared && supported {
        Some(true)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (signed && author && message && exact_sha && only_parent && paths),
))]
pub(crate) fn generated_commit(
    signed: bool,
    author: bool,
    message: bool,
    exact_sha: bool,
    only_parent: bool,
    paths: bool,
) -> bool {
    signed && author && message && exact_sha && only_parent && paths
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (run && single_job && same_attempt && same_head && complete && steps),
))]
pub(crate) fn generation_job(
    run: bool,
    single_job: bool,
    same_attempt: bool,
    same_head: bool,
    complete: bool,
    steps: bool,
) -> bool {
    run && single_job && same_attempt && same_head && complete && steps
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (guide && (correction || ((registered && unique_paths == 7)
        || (!registered && unique_paths == 6)))),
))]
pub(crate) fn generated_paths(
    correction: bool,
    registered: bool,
    guide: bool,
    unique_paths: usize,
) -> bool {
    guide && (correction || unique_paths == if registered { 7 } else { 6 })
}

#[cfg_attr(verus_keep_ghost, verus_spec(latest => ensures
    latest >= observed, current matches Some(old) ==> latest >= old,
    latest == observed || current == Some(latest),
))]
pub(crate) fn latest_reset(current: Option<i64>, observed: i64) -> i64 {
    match current {
        Some(old) if old > observed => old,
        _ => observed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (original_length <= limit && !control),
))]
pub(crate) fn publishable_text(original_length: usize, limit: usize, control: bool) -> bool {
    original_length <= limit && !control
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    complete == (trimmed_length > 0 && original_length <= 30_000 && !nul && !placeholder),
))]
pub(crate) fn reviewed_text(
    trimmed_length: usize,
    original_length: usize,
    nul: bool,
    placeholder: bool,
) -> bool {
    trimmed_length > 0 && original_length <= 30_000 && !nul && !placeholder
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!reviewed && !source_review && !target),
))]
pub(crate) fn correction_open(reviewed: bool, source_review: bool, target: bool) -> bool {
    !reviewed && !source_review && !target
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!paper_review && source_review && !admitted && failed_admission && replaced),
))]
pub(crate) fn failed_review_correction(
    paper_review: bool,
    source_review: bool,
    admitted: bool,
    failed_admission: bool,
    replaced: bool,
) -> bool {
    !paper_review && source_review && !admitted && failed_admission && replaced
}

pub(crate) enum FailedReviewPull {
    Eligible,
    Changed,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    matches!(action, FailedReviewPull::Eligible)
        == (same_pull && merged == Some(false) && head_matches == Some(true)
            && ((!open && closed) || (open && base_matches == Some(true)))),
    matches!(action, FailedReviewPull::Changed)
        == (same_pull && (merged == Some(true) || (merged == Some(false) &&
            (head_matches == Some(false) || (head_matches == Some(true) && open && base_matches == Some(false)))))),
    matches!(action, FailedReviewPull::Unknown)
        == (!matches!(action, FailedReviewPull::Eligible) && !matches!(action, FailedReviewPull::Changed)),
))]
pub(crate) fn failed_review_pull(
    same_pull: bool,
    merged: Option<bool>,
    head_matches: Option<bool>,
    open: bool,
    closed: bool,
    base_matches: Option<bool>,
) -> FailedReviewPull {
    use FailedReviewPull::*;
    match (same_pull, merged, head_matches) {
        (true, Some(true), _) | (true, Some(false), Some(false)) => Changed,
        (true, Some(false), Some(true)) if open => match base_matches {
            Some(true) => Eligible,
            Some(false) => Changed,
            None => Unknown,
        },
        (true, Some(false), Some(true)) if closed => Eligible,
        _ => Unknown,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(skip => ensures skip == (exact_job && skipped && no_steps)))]
pub(crate) fn maintenance_noop(exact_job: bool, skipped: bool, no_steps: bool) -> bool {
    exact_job && skipped && no_steps
}

pub(crate) enum CorrectionHistory {
    Continue,
    Written,
    Unwritten,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    matches!(action, CorrectionHistory::Unwritten) == at_base,
    matches!(action, CorrectionHistory::Written) == (!at_base && correction_commit),
    matches!(action, CorrectionHistory::Continue) == (!at_base && !correction_commit),
))]
pub(crate) fn correction_history(at_base: bool, correction_commit: bool) -> CorrectionHistory {
    if at_base {
        CorrectionHistory::Unwritten
    } else if correction_commit {
        CorrectionHistory::Written
    } else {
        CorrectionHistory::Continue
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (run && exact_pull && failed)))]
pub(crate) fn failed_review_run(run: bool, exact_pull: bool, failed: bool) -> bool {
    run && exact_pull && failed
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (exact_job && failed)))]
pub(crate) fn failed_review_job(exact_job: bool, failed: bool) -> bool {
    exact_job && failed
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (subject && digest)))]
pub(crate) fn correction_replay(subject: bool, digest: bool) -> bool {
    subject && digest
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (revision && source && lean)))]
pub(crate) fn correction_base(revision: bool, source: bool, lean: bool) -> bool {
    revision && source && lean
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == ((en || zh || attribution.is_some() || lean.is_some())
        && (attribution matches Some(n) ==> 1 <= n <= 128)
        && (lean matches Some(n) ==> 0 < n)),
))]
pub(crate) fn correction_fields(
    en: bool,
    zh: bool,
    attribution: Option<usize>,
    lean: Option<usize>,
) -> bool {
    (en || zh || attribution.is_some() || lean.is_some())
        && match attribution {
            Some(n) => n > 0 && n <= 128,
            None => true,
        }
        && match lean {
            Some(n) => n > 0,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (en || zh || attribution || lean)))]
pub(crate) fn correction_differs(en: bool, zh: bool, attribution: bool, lean: bool) -> bool {
    en || zh || attribution || lean
}

#[cfg_attr(verus_keep_ghost, verus_spec(differs => ensures
    differs == !(manuscript_matches && (reading matches Some(text) && ext_equal(title@, text@))),
))]
pub(crate) fn correction_title_differs(
    title: &[u8],
    reading: Option<&[u8]>,
    manuscript_matches: bool,
) -> bool {
    !manuscript_matches
        || match reading {
            Some(text) => !matches!(compare_text(title, text), std::cmp::Ordering::Equal),
            None => true,
        }
}

/// Preserve the original manuscript sections around the two approved title replacements.
#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures
    bytes@ == "# ".spec_bytes() + en@ + "\n".spec_bytes() + preamble@ +
        "\n## 中文题名\n\n".spec_bytes() + zh@ + "\n".spec_bytes() +
        "\n## 中文题面\n\n".spec_bytes() + body@,
))]
pub(crate) fn render_title_erratum(en: &[u8], preamble: &[u8], zh: &[u8], body: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    output.extend_from_slice("# ".as_bytes());
    output.extend_from_slice(en);
    output.extend_from_slice("\n".as_bytes());
    output.extend_from_slice(preamble);
    output.extend_from_slice("\n## 中文题名\n\n".as_bytes());
    output.extend_from_slice(zh);
    output.extend_from_slice("\n".as_bytes());
    output.extend_from_slice("\n## 中文题面\n\n".as_bytes());
    output.extend_from_slice(body);
    output
}

/// Every non-title registry field and every non-title manuscript byte must survive a correction.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (registry && manuscript && digest)))]
pub(crate) fn title_files_match(registry: bool, manuscript: bool, digest: bool) -> bool {
    registry && manuscript && digest
}

/// A title erratum signs an already admitted source and its exact Lean target.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures allowed ==
    (administrator && reviewed && admitted && same_source && same_target)))]
pub(crate) fn may_sign_title_erratum(
    administrator: bool,
    reviewed: bool,
    admitted: bool,
    same_source: bool,
    same_target: bool,
) -> bool {
    administrator && reviewed && admitted && same_source && same_target
}

#[cfg_attr(verus_keep_ghost, verus_spec(replaced => ensures replaced == !ext_equal(old@, new@)))]
pub(crate) fn target_replaced(old: &[u8], new: &[u8]) -> bool {
    !matches!(compare_text(old, new), std::cmp::Ordering::Equal)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    replacement.is_none() ==> allowed == !attested,
    replacement matches Some((source_matches, digest_matches, same_subject))
        ==> allowed == (source_matches && digest_matches &&
            ((!same_subject && !attested) || (same_subject && administrator && attested))),
))]
pub(crate) fn replacement_review_allowed(
    replacement: Option<(bool, bool, bool)>,
    administrator: bool,
    attested: bool,
) -> bool {
    match replacement {
        None => !attested,
        Some((source_matches, digest_matches, same_subject)) => {
            source_matches
                && digest_matches
                && match (same_subject, attested) {
                    (true, true) => administrator,
                    (false, false) => true,
                    _ => false,
                }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (manuscript && preparation && target && input)))]
pub(crate) fn correction_files(
    manuscript: bool,
    preparation: bool,
    target: bool,
    input: bool,
) -> bool {
    manuscript && preparation && target && input
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (entry && files)))]
pub(crate) fn original_workspace(entry: bool, files: bool) -> bool {
    entry && files
}

pub(crate) struct SiteReviewPull {
    pub commit: bool,
    pub signed_bot: bool,
    pub verified: bool,
    pub head_repository: bool,
    pub head_ref: bool,
    pub base_repository: bool,
    pub base_ref: bool,
    pub pull_bot: bool,
    pub same_author: bool,
    pub merged: bool,
    pub merge_bot: bool,
    pub same_merger: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (facts.commit && facts.signed_bot && facts.verified && facts.head_repository && facts.head_ref && facts.base_repository && facts.base_ref
        && facts.pull_bot && facts.same_author && (!facts.merged || (facts.merge_bot && facts.same_merger))),
))]
pub(crate) fn site_review_pull(facts: SiteReviewPull) -> bool {
    facts.commit
        && facts.signed_bot
        && facts.verified
        && facts.head_repository
        && facts.head_ref
        && facts.base_repository
        && facts.base_ref
        && facts.pull_bot
        && facts.same_author
        && (!facts.merged || (facts.merge_bot && facts.same_merger))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (same_pull && same_head && closed_and_merged && merge_commit),
))]
pub(crate) fn source_review_merge_readback(
    same_pull: bool,
    same_head: bool,
    closed_and_merged: bool,
    merge_commit: bool,
) -> bool {
    same_pull && same_head && closed_and_merged && merge_commit
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (exact || (default_false && expected_false && missing)),
))]
pub(crate) fn rule_parameter(
    exact: bool,
    default_false: bool,
    expected_false: bool,
    missing: bool,
) -> bool {
    exact || (default_false && expected_false && missing)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (same_header && actual == required && all_rules),
))]
pub(crate) fn proof_ruleset(
    same_header: bool,
    actual: usize,
    required: usize,
    all_rules: bool,
) -> bool {
    same_header && actual == required && all_rules
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (url && json && secure)))]
pub(crate) fn webhook_config(url: bool, json: bool, secure: bool) -> bool {
    url && json && secure
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (managed && event_count == expected)))]
pub(crate) fn complete_webhook(managed: bool, event_count: usize, expected: usize) -> bool {
    managed && event_count == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (id == 41_898_282 && login && bot),
))]
pub(crate) fn actions_uploader(id: u64, login: bool, bot: bool) -> bool {
    id == 41_898_282 && login && bot
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (same_ticket && waiters > 0),
))]
pub(crate) fn share_file_read(same_ticket: bool, waiters: usize) -> bool {
    same_ticket && waiters > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (size > 0 && size <= limit && !controls),
))]
pub(crate) fn subject_name(size: usize, limit: usize, controls: bool) -> bool {
    size > 0 && size <= limit && !controls
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (authors <= 128 && (authors > 0 || year.is_some() || source_year.is_some())
        && (year matches Some(y) ==> 1 <= y <= 9999)
        && (source_year matches Some(y) ==> 1 <= y <= 9999)),
))]
pub(crate) fn reference_origin(
    authors: usize,
    year: Option<u16>,
    source_year: Option<u16>,
) -> bool {
    authors <= 128
        && (authors > 0 || year.is_some() || source_year.is_some())
        && matches!(year, None | Some(1..=9999))
        && matches!(source_year, None | Some(1..=9999))
}

pub(crate) enum Contribution {
    Proof,
    Resolution,
    SpecialCase,
    Unknown,
}
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (digest && ((kind is Proof && prior_proof) || (kind is Resolution && open_as_of) || kind is SpecialCase)),
))]
pub(crate) fn applicable_contribution(
    kind: Contribution,
    prior_proof: bool,
    open_as_of: bool,
    digest: bool,
) -> bool {
    digest
        && match kind {
            Contribution::Proof => prior_proof,
            Contribution::Resolution => open_as_of,
            Contribution::SpecialCase => true,
            Contribution::Unknown => false,
        }
}

#[cfg(verus_keep_ghost)]
verus! {
    spec fn alnum(c: u8) -> bool { letter(c) || 48 <= c <= 57 }
    spec fn slug_prefix(bytes: Seq<u8>, n: nat) -> Seq<u8>
        recommends n <= bytes.len()
        decreases n
    {
        if n == 0 { Seq::empty() } else {
            let i = n as int - 1;
            let c = bytes[i];
            let earlier = slug_prefix(bytes, i as nat);
            if !alnum(c) { earlier }
            else if (i == 0 || !alnum(bytes[i-1])) && 97 <= c <= 122 { earlier.push((c - 32) as u8) }
            else { earlier.push(c) }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result matches Some(value) ==> value@ == slug_prefix(title@, title@.len()),
    result.is_some() == (forall|j:int| 0 <= j < title.len() ==> #[trigger] title@[j] < 128),
))]
pub(crate) fn title_slug(title: &[u8]) -> Option<Vec<u8>> {
    let mut slug = Vec::new();
    let mut i = 0;
    let mut new_word = true;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= title.len(), slug@ == slug_prefix(title@, i as nat),
            new_word == (i == 0 || !alnum(title@[i as int - 1])),
            forall|j:int| 0 <= j < i ==> #[trigger] title@[j] < 128,
        decreases title.len() - i,
    ))]
    while i < title.len() {
        let c = title[i];
        if c >= 128 {
            return None;
        }
        let word = matches!(c,48..=57 | 65..=90 | 97..=122);
        if word {
            slug.push(if new_word && (97..=122).contains(&c) {
                c - 32
            } else {
                c
            });
        }
        new_word = !word;
        i += 1;
    }
    Some(slug)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!author && !owner && first && paper && source && complete && same_assignment),
))]
pub(crate) fn independent_receipt(
    author: bool,
    owner: bool,
    first: bool,
    paper: bool,
    source: bool,
    complete: bool,
    same_assignment: bool,
) -> bool {
    !author && !owner && first && paper && source && complete && same_assignment
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (unique && faithful && creates),
))]
pub(crate) fn accepted_paper_check(unique: bool, faithful: bool, creates: bool) -> bool {
    unique && faithful && creates
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (repository && revision)))]
pub(crate) fn workspace_commit_matches(repository: bool, revision: bool) -> bool {
    repository && revision
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (path && (mode == 33188 || mode == 33261) && complete_text && length <= 1048576 && size && oid),
))]
pub(crate) fn workspace_blob_usable(
    path: bool,
    mode: u64,
    complete_text: bool,
    length: usize,
    size: bool,
    oid: bool,
) -> bool {
    path && (mode == 0o100644 || mode == 0o100755)
        && complete_text
        && length <= 1_048_576
        && size
        && oid
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (received == threshold && received > 0)))]
pub(crate) fn complete_receipts(received: usize, threshold: usize) -> bool {
    received == threshold && received > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (source && target)))]
pub(crate) fn same_review_digests(source: bool, target: bool) -> bool {
    source && target
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next.is_some() == (current < i64::MAX),
    next matches Some(n) ==> n as int == current + 1,
))]
pub(crate) fn next_revision(current: i64) -> Option<i64> {
    current.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (owner && installation)))]
pub(crate) fn installation_scope(owner: bool, installation: bool) -> bool {
    owner && installation
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (new_key && historical && (reserved || assigned))))]
pub(crate) fn disambiguate_tag(
    new_key: bool,
    historical: bool,
    reserved: bool,
    assigned: bool,
) -> bool {
    historical && new_key && (reserved || assigned)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (different && !existing_alias)))]
pub(crate) fn record_alias(different: bool, existing_alias: bool) -> bool {
    different && !existing_alias
}

#[cfg(verus_keep_ghost)]
verus! {
    // Missing neighbours delimit the text in the same way as punctuation.
    spec fn scalar(text: Seq<char>, i: int) -> char {
        if 0 <= i < text.len() { text[i] } else { '\0' }
    }

    spec fn blank(c: char) -> bool {
        matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{00a0}' | '\u{2009}' | '\u{202f}' | '\u{3000}')
    }

    spec fn left_boundary(text: Seq<char>, end: int) -> int
        decreases end
    {
        if end <= 0 || !blank(scalar(text, end - 1)) { end }
        else { left_boundary(text, end - 1) }
    }

    spec fn right_boundary(text: Seq<char>, start: int) -> int
        decreases text.len() - start
    {
        if start >= text.len() || !blank(scalar(text, start)) { start }
        else { right_boundary(text, start + 1) }
    }

    spec fn math_at(text: Seq<char>, i: int) -> bool {
        let c = scalar(text, i);
        let next = scalar(text, i + 1);
        let left = left_boundary(text, i);
        let right = right_boundary(text, i + 1);
        explicit_marker(c, next, scalar(text,i-1),scalar(text,i-2))
            || (superscript(c) && !superscript(scalar(text, i-1))
                && !named_power_base(scalar(text,i-4),scalar(text,i-3),scalar(text,i-2),scalar(text,i-1)))
            || (arithmetic_sign(c) && !compound_hyphen(c, scalar(text,i-1), next,
                scalar(text,i+2), scalar(text,i+3), scalar(text,i+4))
                && arithmetic_operands(c, left < i || right > i + 1,
                scalar(text,left-2),scalar(text,left-1),scalar(text,right),scalar(text,right+1)))
            || (c == '(' && variable(scalar(text,i-1)) && !variable(scalar(text,i-2))
                && (variable(next) || decimal(next)) && scalar(text,i+2) == ')')
    }
}

// The return expressions specify character classes and local grammar used by
// the quantified scan below. Their inputs are Unicode scalar values.
#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == decimal(c)))]
fn decimal(c: char) -> bool {
    matches!(c as u32, 48..=57)
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == variable(c)))]
fn variable(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | 'Α'..='Ω' | 'α'..='ω' | 'µ')
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == superscript(c)))]
fn superscript(c: char) -> bool {
    matches!(c, '¹' | '²' | '³' | '⁰' | 'ⁱ' | '⁴'..='⁹' | 'ⁿ')
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == named_power_base(a,b,c,d)))]
fn named_power_base(a: char, b: char, c: char, d: char) -> bool {
    (!variable(c) && matches!(d, 'L' | 'C' | 'H' | 'W' | 'm' | 's' | 'g'))
        || (!variable(b)
            && matches!(
                (c, d),
                ('c' | 'm' | 'k' | 'd' | 'n' | 'µ', 'm') | ('m', 's') | ('k', 'g')
            ))
        || (!variable(a) && matches!((b, c, d), ('m', 'o', 'l')))
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == explicit_marker(c,next,previous,before)))]
fn explicit_marker(c: char, next: char, previous: char, before: char) -> bool {
    matches!(c, '\\' | '<' | '>' | '±' | '×' | '÷' | '¼' | '½' | '¾' | '⅐'..='⅟' | 'ℂ' | 'ℕ' | 'ℍ' | 'ℙ'..='ℝ' | 'ℤ' | 'ℵ'..='ℸ' | '⁺'..='⁾' | '₊'..='₎'
        | '⁄' | '⁡'..='⁤' | '←'..='⇿' | '∀'..='⋿' | '⟀'..='⟿' | '⤀'..='⫿'
        | '𝐀'..='𝟿' | '＝' | '＜' | '＞' | '＋' | '＾')
        || (c == '$'
            && !decimal(next)
            && !(previous == '\0'
                && matches!(next, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')))
        || ((c == '^'
            || (c == '_'
                && (next == '{' || (!variable(before) && variable(previous)) || previous == '}')))
            && (variable(next) || decimal(next) || next == '{'))
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == arithmetic_sign(c)))]
fn arithmetic_sign(c: char) -> bool {
    matches!(c, '+' | '*' | '/' | '-' | '·' | '=')
}

// Two letter names joined to a word, as in α-z-relative, form one term.
// A bare difference, a spaced operator or a numeric operand is still math.
#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == compound_hyphen(c,left,right,sep,first,second)))]
fn compound_hyphen(c: char, left: char, right: char, sep: char, first: char, second: char) -> bool {
    c == '-'
        && variable(left)
        && variable(right)
        && sep == '-'
        && variable(first)
        && variable(second)
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == arithmetic_operands(c,spaced,before,left,right,after)))]
fn arithmetic_operands(
    c: char,
    spaced: bool,
    before: char,
    left: char,
    right: char,
    after: char,
) -> bool {
    let left_var =
        variable(left) && !matches!(before, 'A'..='Z' | 'a'..='z' | 'À'..='ʯ' | 'Α'..='ω');
    let right_var =
        variable(right) && !matches!(after, 'A'..='Z' | 'a'..='z' | 'À'..='ʯ' | 'Α'..='ω');
    let left_operand = left_var
        || matches!(left, '₀'..='₉' | 'ₐ'..='ₜ')
        || superscript(left)
        || decimal(left)
        || left == ')';
    let right_operand = right_var || decimal(right) || right == '(';
    // Book and page ranges, numeric dates and DOI segments use '-' and '/'.
    if c == '=' {
        // A printed reserved-character list, e.g. "& = #", has no operands.
        left == '\0'
            || right == '\0'
            || variable(left)
            || variable(right)
            || decimal(left)
            || decimal(right)
            || (left as u32) >= 128
            || (right as u32) >= 128
            || matches!(left, ')' | ']' | '}')
            || matches!(right, '(' | '[' | '{')
    } else {
        left_operand
            && right_operand
            && !(c == '/'
                && !spaced
                && matches!(left as u32, 65..=90)
                && matches!(right as u32, 65..=90))
            && (matches!(c, '+' | '*' | '·')
                || (c == '/' && spaced)
                || (left_var && !decimal(before))
                || (right_var && !decimal(after))
                || left == ')'
                || right == '(')
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(c => ensures c == scalar(text@, i as int - offset as int)))]
fn before(text: &[char], i: usize, offset: usize) -> char {
    if i >= offset && i - offset < text.len() {
        text[i - offset]
    } else {
        '\0'
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(c => ensures c == scalar(text@, i as int + offset as int)))]
fn after(text: &[char], i: usize, offset: usize) -> char {
    if i < text.len() && offset < text.len() - i {
        text[i + offset]
    } else {
        '\0'
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == blank(c)))]
fn formula_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\r' | '\u{00a0}' | '\u{2009}' | '\u{202f}' | '\u{3000}'
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => requires i < text.len(),
    ensures ok == math_at(text@, i as int),
))]
fn formula_at(text: &[char], i: usize) -> bool {
    let c = text[i];
    let next = after(text, i, 1);
    if explicit_marker(c, next, before(text, i, 1), before(text, i, 2)) {
        return true;
    }
    let previous = before(text, i, 1);
    if superscript(c) {
        return !superscript(previous)
            && !named_power_base(
                before(text, i, 4),
                before(text, i, 3),
                before(text, i, 2),
                previous,
            );
    }
    if !arithmetic_sign(c) {
        return c == '('
            && variable(previous)
            && !variable(before(text, i, 2))
            && (variable(next) || decimal(next))
            && after(text, i, 2) == ')';
    }
    let mut left = i;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant left <= i, i < text.len(),
        left_boundary(text@,left as int) == left_boundary(text@,i as int), decreases left))]
    while left > 0 && formula_space(text[left - 1]) {
        left -= 1;
    }
    let mut right = i + 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i < right <= text.len(),
        right_boundary(text@,right as int) == right_boundary(text@,i as int + 1),
        decreases text.len() - right))]
    while right < text.len() && formula_space(text[right]) {
        right += 1;
    }
    !compound_hyphen(
        c,
        previous,
        next,
        after(text, i, 2),
        after(text, i, 3),
        after(text, i, 4),
    ) && arithmetic_operands(
        c,
        left < i || right > i + 1,
        before(text, left, 2),
        before(text, left, 1),
        after(text, right, 0),
        after(text, right, 1),
    )
}

#[cfg(verus_keep_ghost)]
verus! {
    spec fn doi_stem(text: Seq<char>, i: int, count: int) -> bool {
        4 <= count <= 9
            && scalar(text, i-count-3) == '1' && scalar(text, i-count-2) == '0'
            && scalar(text, i-count-1) == '.'
            && forall|j:int| i-count <= j < i ==> decimal(#[trigger] scalar(text,j))
    }

    spec fn citation_slash(text: Seq<char>, i: int) -> bool {
        let next = scalar(text, i + 1);
        scalar(text,i) == '/' && matches!(next, 'a'..='z' | 'A'..='Z' | '0'..='9') && (
            web_scheme_end(scalar(text,i-7),scalar(text,i-6),scalar(text,i-5),scalar(text,i-4),
                scalar(text,i-3),scalar(text,i-2),scalar(text,i-1))
            || exists|count:int| doi_stem(text, i, count))
    }

    // A citation token ends at the first character outside the URI grammar.
    // This leaves adjacent TeX delimiters and Unicode mathematical signs visible.
    spec fn in_citation(text: Seq<char>, i: int) -> bool
        decreases i + 1
    {
        i >= 0 && citation_char(scalar(text,i))
            && (citation_slash(text,i) || in_citation(text, i-1))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == citation_char(c)))]
fn citation_char(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | ':' | '/' | '?' | '#' | '.' | '~'
        | '-' | '_' | '%' | '=' | '&' | '+' | '@' | '(' | ')')
}

#[cfg_attr(verus_keep_ghost, verus_verify(dual_spec))]
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == web_scheme_end(a,b,c,d,e,colon,slash)))]
fn web_scheme_end(a: char, b: char, c: char, d: char, e: char, colon: char, slash: char) -> bool {
    colon == ':'
        && slash == '/'
        && (matches!((b, c, d, e), ('h', 't', 't', 'p'))
            || matches!((a, b, c, d, e), ('h', 't', 't', 'p', 's')))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => requires i < text.len(),
    ensures ok == citation_slash(text@,i as int),
))]
fn starts_citation_suffix(text: &[char], i: usize) -> bool {
    if text[i] != '/' || !matches!(after(text,i,1), 'a'..='z' | 'A'..='Z' | '0'..='9') {
        return false;
    }
    if web_scheme_end(
        before(text, i, 7),
        before(text, i, 6),
        before(text, i, 5),
        before(text, i, 4),
        before(text, i, 3),
        before(text, i, 2),
        before(text, i, 1),
    ) {
        return true;
    }
    // DOI registrants consist of 4 to 9 digits, e.g. 10.1007/...
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant count <= 9, count <= i, i < text.len(),
            forall|j:int| i as int - count <= j < i ==> decimal(#[trigger] scalar(text@,j)),
        decreases 9-count,
    ))]
    while count < 9 && count < i && decimal(text[i - count - 1]) {
        count += 1;
    }
    let stem = count >= 4
        && before(text, i - count, 3) == '1'
        && before(text, i - count, 2) == '0'
        && before(text, i - count, 1) == '.';
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(stem == doi_stem(text@, i as int, count as int));
        assert forall|n:int| doi_stem(text@, i as int, n) implies n == count by {
            if n < count { assert(decimal(scalar(text@,i as int-n-1))); }
            if n > count { assert(decimal(scalar(text@,i as int-count-1))); }
        }
    }
    stem
}

/// Plain display prose forbids any position matching the documented formula
/// grammar. Unquoted natural-language mathematical statements are ordinary prose.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures
    found == (exists|i:int| 0 <= i < text.len() && math_at(text@, i) && !in_citation(text@, i)),
))]
pub(crate) fn contains_display_formula(text: &[char]) -> bool {
    let mut i = 0;
    let mut citation = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= text.len(), citation == in_citation(text@, i as int - 1),
            forall|j:int| 0 <= j < i ==> (!math_at(text@, j) || in_citation(text@, j)),
        decreases text.len() - i,
    ))]
    while i < text.len() {
        citation = citation_char(text[i]) && (citation || starts_citation_suffix(text, i));
        if !citation && formula_at(text, i) {
            return true;
        }
        i += 1;
    }
    false
}

/// A public fallback may use a complete stored string only when it is both
/// nonblank and free of formula markers at every character position.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (nonblank && !(exists|i:int| 0 <= i < text.len() && math_at(text@, i) && !in_citation(text@, i))),
))]
pub(crate) fn readable_public_prose(text: &[char], nonblank: bool) -> bool {
    nonblank && !contains_display_formula(text)
}

#[cfg_attr(verus_keep_ghost, verus_spec(reject => ensures
    reject == ((receipt_label && digest) || target_identity || (quote && byte_range && tagged_digest)),
))]
pub(crate) fn source_receipt_line(
    receipt_label: bool,
    digest: bool,
    target_identity: bool,
    quote: bool,
    byte_range: bool,
    tagged_digest: bool,
) -> bool {
    (receipt_label && digest) || target_identity || (quote && byte_range && tagged_digest)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (subjects <= 32 && references <=32)))]
pub(crate) fn metadata_size(subjects: usize, references: usize) -> bool {
    subjects <= 32 && references <= 32
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (http && host && !user && !password && !space)))]
pub(crate) fn reference_url(
    http: bool,
    host: bool,
    user: bool,
    password: bool,
    space: bool,
) -> bool {
    http && host && !user && !password && !space
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (unique && actions && size > 0 && size <= limit)))]
pub(crate) fn release_asset(unique: bool, actions: bool, size: u64, limit: u64) -> bool {
    unique && actions && size > 0 && size <= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (named && completed && required_steps)))]
pub(crate) fn required_job(named: bool, completed: bool, required_steps: bool) -> bool {
    named && completed && required_steps
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == (if saved { Some(true) } else if automatic && selected_skip { Some(false) } else { None })
))]
pub(crate) fn publisher_receipt(saved: bool, automatic: bool, selected_skip: bool) -> Option<bool> {
    if saved {
        Some(true)
    } else if automatic && selected_skip {
        Some(false)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (length == expected && digest)))]
pub(crate) fn asset_integrity(length: usize, expected: usize, digest: bool) -> bool {
    length == expected && digest
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (capacity >= used as int + chunk)))]
pub(crate) fn body_fits(used: usize, chunk: usize, capacity: usize) -> bool {
    used <= capacity && chunk <= capacity - used
}

/// A stored GitHub file must fit the shared cache and match its scoped checksum.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (bytes <= capacity && checksum_matches),
))]
pub(crate) fn cached_file_valid(bytes: usize, capacity: usize, checksum_matches: bool) -> bool {
    body_fits(0, bytes, capacity) && checksum_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (path && regular && base64)))]
pub(crate) fn pinned_file(path: bool, regular: bool, base64: bool) -> bool {
    path && regular && base64
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (same_key && before_expiration)))]
pub(crate) fn reusable_pinned_file(same_key: bool, before_expiration: bool) -> bool {
    same_key && before_expiration
}

/// Only one explicit validator may stand for a cached, validated commit.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (single_tag && commit && tree)))]
pub(crate) fn branch_validator_usable(single_tag: bool, commit: bool, tree: bool) -> bool {
    single_tag && commit && tree
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (status == 304 && requested && same_grant)))]
pub(crate) fn branch_revalidated(status: u16, requested: bool, same_grant: bool) -> bool {
    status == 304 && requested && same_grant
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (scope && repository && from && to && live)))]
pub(crate) fn reusable_ancestry(
    scope: bool,
    repository: bool,
    from: bool,
    to: bool,
    live: bool,
) -> bool {
    scope && repository && from && to && live
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures (result is Some) == (base_matches && valid_merge_base),
            result matches Some(value) ==> value == merge_is_base,
))]
pub(crate) fn ancestor_result(
    base_matches: bool,
    valid_merge_base: bool,
    merge_is_base: bool,
) -> Option<bool> {
    if base_matches && valid_merge_base {
        Some(merge_is_base)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (parsed > 0 && canonical)))]
pub(crate) fn github_id(parsed: u64, canonical: bool) -> bool {
    parsed > 0 && canonical
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (first && !saved && !other_subject && !known_label)))]
pub(crate) fn new_subject_key(
    first: bool,
    saved: bool,
    other_subject: bool,
    known_label: bool,
) -> bool {
    first && !saved && !other_subject && !known_label
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (previous < observed)))]
pub(crate) fn extend_quota(previous: i64, observed: i64) -> bool {
    observed > previous
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (origin && !username && !password)))]
pub(crate) fn asset_redirect(origin: bool, username: bool, password: bool) -> bool {
    origin && !username && !password
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (!already_found && blob && regular)))]
pub(crate) fn regular_blob(already_found: bool, blob: bool, regular: bool) -> bool {
    !already_found && blob && regular
}

/// A missing current FILEMAP must also be absent from the verified initial tree.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    read == (!at_initial_tree && !initial_absence_confirmed),
))]
pub(crate) fn initial_filemap_read_required(
    at_initial_tree: bool,
    initial_absence_confirmed: bool,
) -> bool {
    !at_initial_tree && !initial_absence_confirmed
}

/// Whether preparing this path needs a write. Only the original manuscript may be replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures
    write == if !present { Some(true) } else if expected { Some(false) }
             else if original_manuscript { Some(true) } else { None }
))]
pub(crate) fn publication_blob_write(
    present: bool,
    expected: bool,
    original_manuscript: bool,
) -> Option<bool> {
    if !present {
        Some(true)
    } else if expected {
        Some(false)
    } else if original_manuscript {
        Some(true)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (tree && directory)))]
pub(crate) fn directory_tree(tree: bool, directory: bool) -> bool {
    tree && directory
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (count == 1 && fields)))]
pub(crate) fn frozen_registration(count: usize, fields: bool) -> bool {
    count == 1 && fields
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (count == 1 && preparing && primary && supports_review)))]
pub(crate) fn correction_target(
    count: usize,
    preparing: bool,
    primary: bool,
    supports_review: bool,
) -> bool {
    count == 1 && preparing && primary && supports_review
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (node && !draft && head)))]
pub(crate) fn ready_pull(node: bool, draft: bool, head: bool) -> bool {
    node && !draft && head
}

#[cfg(verus_keep_ghost)]
verus! {
    spec fn lex_less(left: Seq<u8>, right: Seq<u8>) -> bool {
        (exists|i:int| 0 <= i < left.len() && i < right.len() &&
            #[trigger] left[i] < #[trigger] right[i] &&
            forall|j:int| 0 <= j < i ==> left[j] == right[j]) ||
        (left.len() < right.len() &&
            forall|j:int| 0 <= j < left.len() ==> left[j] == right[j])
    }
}

/// Compare the UTF-8 bytes used by Git object names, role labels and stored ISO dates.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures
    (order is Less) == lex_less(left@,right@),
    (order is Equal) == ext_equal(left@,right@),
))]
fn compare_text(left: &[u8], right: &[u8]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= left.len(), index <= right.len(),
        forall|j:int| 0 <= j < index ==> left@[j] == right@[j],
        decreases left.len() - index,
    ))]
    while index < left.len() && index < right.len() {
        match left[index].cmp(&right[index]) {
            Ordering::Equal => index += 1,
            different => return different,
        }
    }
    left.len().cmp(&right.len())
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (kind.spec_bytes() == "open-question".spec_bytes()
        || kind.spec_bytes() == "written-result".spec_bytes()),
))]
pub(crate) fn valid_registration_kind(kind: &str) -> bool {
    let bytes = kind.as_bytes();
    matches!(
        compare_text(bytes, "open-question".as_bytes()),
        std::cmp::Ordering::Equal
    ) || matches!(
        compare_text(bytes, "written-result".as_bytes()),
        std::cmp::Ordering::Equal
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures
    changed.is_some() == (requested matches Some(kind) && kind.spec_bytes() != current.spec_bytes()),
    changed.is_some() ==> changed == requested,
))]
pub(crate) fn changed_registration_kind<'a>(
    current: &str,
    requested: Option<&'a str>,
) -> Option<&'a str> {
    match requested {
        Some(kind)
            if !matches!(
                compare_text(current.as_bytes(), kind.as_bytes()),
                std::cmp::Ordering::Equal
            ) =>
        {
            Some(kind)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures
    visible == (verified matches Some(revision) && revision@ == claim@),
))]
pub(crate) fn visible_claim(verified: Option<&[u8]>, claim: &[u8]) -> bool {
    match verified {
        Some(revision) => matches!(compare_text(revision, claim), std::cmp::Ordering::Equal),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures
    first == !(exists|i:int| 0 <= i < seen.len() &&
        vstd::utf8::encode_utf8(#[trigger] seen@[i]@) == role@),
))]
pub(crate) fn first_literature_role(seen: &[String], role: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= seen.len(), forall|i:int| 0 <= i < index ==>
            vstd::utf8::encode_utf8(#[trigger] seen@[i]@) != role@,
        decreases seen.len() - index,
    ))]
    while index < seen.len() {
        let previous_role = seen[index].as_str();
        if matches!(
            compare_text(previous_role.as_bytes(), role),
            std::cmp::Ordering::Equal
        ) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(replace => ensures
    replace == (role@ == vstd::string::StringSliceAdditionalSpecFns::spec_bytes("open-as-of") && (candidate matches Some(new) &&
        (current.is_none() || (current matches Some(old) && lex_less(old@,new@))))),
))]
pub(crate) fn replace_open_date(
    role: &[u8],
    current: Option<&[u8]>,
    candidate: Option<&[u8]>,
) -> bool {
    if !matches!(
        compare_text(role, "open-as-of".as_bytes()),
        std::cmp::Ordering::Equal
    ) {
        return false;
    }
    match (current, candidate) {
        (Some(old), Some(new)) => matches!(compare_text(old, new), std::cmp::Ordering::Less),
        (None, Some(_)) => true,
        _ => false,
    }
}
