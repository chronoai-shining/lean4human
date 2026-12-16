//! Rules shared by the catalog HTTP adapters and background projections.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(advance => ensures
    advance == (identical && previous > 0 && previous < incoming),
))]
pub(crate) fn advance_honors_row(previous: i64, incoming: i64, identical: bool) -> bool {
    identical && previous > 0 && previous < incoming
}

#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures
    wait as int == 600000 - (millis as int % 600000), 0 < wait <= 600000,
))]
pub(crate) fn window_delay(millis: i64) -> u64 {
    let remainder = millis % 600_000;
    if remainder < 0 {
        (-remainder) as u64
    } else {
        (600_000 - remainder) as u64
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures
    wait as int == 600000 - (millis as int % 600000) + (if kind is Hot { 5000int }
        else if kind is Honors { 4000int } else { 0int }),
    0 < wait <= 605000,
))]
pub(crate) fn calibration_delay(millis: i64, kind: super::FeedKind) -> u64 {
    window_delay(millis)
        + match kind {
            super::FeedKind::Hot => 5_000,
            super::FeedKind::Honors => 4_000,
            super::FeedKind::Ledger | super::FeedKind::Taxonomy => 0,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (stored == Some(observed) && observed >= expected && unavailable),
))]
pub(crate) fn recovers_feed(
    stored: Option<i64>,
    observed: i64,
    expected: i64,
    unavailable: bool,
) -> bool {
    stored == Some(observed) && observed >= expected && unavailable
}

#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures
    wait == ((published matches Some(p) && p >= current) || (claimed matches Some(c) && c > current)),
))]
pub(crate) fn ledger_waits_for_boundary(
    published: Option<i64>,
    claimed: Option<i64>,
    current: i64,
) -> bool {
    matches!(published, Some(p) if p >= current) || matches!(claimed, Some(c) if c > current)
}

/// Each modern publication increments its sequence; an older API can advance
/// the window while preserving the sequence during a rolling deployment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_some() == (sequence >= 0 && window as int + sequence as int <= i64::MAX),
    result matches Some(v) ==> v as int == window as int + sequence as int,
))]
pub(crate) fn ledger_version(window: i64, sequence: i64) -> Option<i64> {
    if sequence < 0 {
        None
    } else {
        window.checked_add(sequence)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (distinct_authors <= problems)))]
pub(crate) fn ledger_discoverers(distinct_authors: u64, problems: u64) -> bool {
    distinct_authors <= problems
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (0 <= millis <= 4294967295000int && (zero || positive_decimal) && valid_problem),
))]
pub(crate) fn contributor_cursor(
    millis: i64,
    zero: bool,
    positive_decimal: bool,
    valid_problem: bool,
) -> bool {
    (0..=4_294_967_295_000).contains(&millis) && (zero || positive_decimal) && valid_problem
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (1 <= limit <= 50)))]
pub(crate) fn page_limit(limit: usize) -> bool {
    (1..=50).contains(&limit)
}

#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures
    end <= total, end as int == if start as int + limit <= total { start as int + limit } else { total as int },
))]
pub(crate) fn page_end(start: usize, limit: usize, total: usize) -> usize {
    start.saturating_add(limit).min(total)
}

/// A successfully inserted ballot owns exactly the successor of the previous total.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next.is_some() == (0 <= last < i64::MAX),
    next matches Some(n) ==> n as int == last as int + 1,
))]
pub(crate) fn next_ballot_count(last: i64) -> Option<i64> {
    if last < 0 {
        None
    } else {
        last.checked_add(1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (same_stamp && unexpired)))]
pub(crate) fn profile_cache_hit(same_stamp: bool, unexpired: bool) -> bool {
    same_stamp && unexpired
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (same_stamp && latest_load && unexpired)))]
pub(crate) fn profile_cache_admit(same_stamp: bool, latest_load: bool, unexpired: bool) -> bool {
    same_stamp && latest_load && unexpired
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (same_receipt && landed && same_target)))]
pub(crate) fn profile_work_current(same_receipt: bool, landed: bool, same_target: bool) -> bool {
    same_receipt && landed && same_target
}

#[cfg_attr(verus_keep_ghost, verus_spec(accept => ensures accept == (count as int + 1 <= 3)))]
pub(crate) fn include_highlight(count: usize) -> bool {
    count < 3
}

/// Ignore delayed or repeated ballot deliveries already present in the local ranking.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures update == (committed > installed)))]
pub(crate) fn new_hot_count(installed: u64, committed: u64) -> bool {
    committed > installed
}

#[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures visible == (index < 20)))]
pub(crate) fn visible_hot_slot(index: usize) -> bool {
    index < hot_limit()
}

/// Replay durable actor updates over a completed MongoDB read. A settlement removes
/// the row even if an earlier ballot's delivery arrives after the settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    change.is_none() ==> result == Some(scanned),
    change == Some(None::<u64>) ==> result.is_none(),
    forall |n: u64| change == Some(Some(n)) ==> result == Some(if n > scanned { n } else { scanned }),
))]
pub(crate) fn hot_count_after_refresh(scanned: u64, change: Option<Option<u64>>) -> Option<u64> {
    match change {
        None => Some(scanned),
        Some(Some(n)) => Some(scanned.max(n)),
        Some(None) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (count <= max && !control)))]
pub(crate) fn query_text(count: usize, max: usize, control: bool) -> bool {
    count <= max && !control
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    chinese ==> result == zh, !chinese ==> result == en,
))]
pub(crate) fn label<'a>(chinese: bool, en: &'a str, zh: &'a str) -> &'a str {
    if chinese {
        zh
    } else {
        en
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures
    provided.is_some() ==> Some(value) == provided,
    provided.is_none() && known.is_some() ==> Some(value) == known,
    provided.is_none() && known.is_none() ==> value == fallback,
))]
pub(crate) fn subject_label<'a>(
    provided: Option<&'a str>,
    known: Option<&'a str>,
    fallback: &'a str,
) -> &'a str {
    provided.unwrap_or(known.unwrap_or(fallback))
}

#[derive(Clone, Copy)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(
        PartialEq,
        Eq,
        Debug,
        serde::Deserialize,
        std::hash::Hash,
        Ord,
        PartialOrd,
        serde::Serialize,
        utoipa::ToSchema
    )
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "lowercase"))]
pub(crate) enum TagCategory {
    Subject,
    Source,
    Form,
    Collection,
    Status,
    Background,
    Contribution,
}

/// The primary description of the exact published proposition in its chosen source edition.
#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(PartialEq, Eq, Debug))]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize, utoipa::ToSchema)
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "kebab-case"))]
pub(crate) enum SourceForm {
    ProvedInSource,
    Conjecture,
    OpenQuestion,
    Definition,
    Other,
}

impl SourceForm {
    #[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures equal == (self == other)))]
    fn same(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::ProvedInSource, Self::ProvedInSource)
                | (Self::Conjecture, Self::Conjecture)
                | (Self::OpenQuestion, Self::OpenQuestion)
                | (Self::Definition, Self::Definition)
                | (Self::Other, Self::Other)
        )
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(key => ensures
        (self is ProvedInSource) ==> key == "proved-in-source",
        (self is Conjecture) ==> key == "conjecture",
        (self is OpenQuestion) ==> key == "open-question",
        (self is Definition) ==> key == "definition",
        (self is Other) ==> key == "other",
    ))]
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::ProvedInSource => "proved-in-source",
            Self::Conjecture => "conjecture",
            Self::OpenQuestion => "open-question",
            Self::Definition => "definition",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(PartialEq, Eq, Debug))]
pub(crate) enum SourceFormSelection {
    Missing,
    One(SourceForm),
    Conflict,
}

#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(PartialEq, Eq, Debug))]
pub(crate) enum SourceFormWrite {
    Keep,
    Inherit(SourceForm),
    Missing,
    Conflict,
}

impl SourceFormSelection {
    #[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
        (action is Keep) == (self matches Self::One(actual) && (paper.is_none() || paper == Some(actual))),
        (action is Missing) == (self is Missing && paper.is_none()),
        forall|form: SourceForm| (action == SourceFormWrite::Inherit(form)) == (self is Missing && paper == Some(form)),
        (action is Conflict) == (self is Conflict || (self matches Self::One(actual) && paper.is_some() && paper != Some(actual))),
    ))]
    pub(crate) fn for_write(self, paper: Option<SourceForm>) -> SourceFormWrite {
        match (self, paper) {
            (Self::Missing, Some(form)) => SourceFormWrite::Inherit(form),
            (Self::Missing, None) => SourceFormWrite::Missing,
            (Self::One(actual), Some(expected)) if !actual.same(expected) => {
                SourceFormWrite::Conflict
            }
            (Self::One(_), _) => SourceFormWrite::Keep,
            (Self::Conflict, _) => SourceFormWrite::Conflict,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selection => ensures
    (selection is Missing) == (forms.len() == 0),
    forall|form: SourceForm| (selection == SourceFormSelection::One(form)) ==
        (forms.len() > 0 && forall|i:int| 0 <= i < forms.len() ==> #[trigger] forms@[i] == form),
    (selection is Conflict) == (exists|i:int| 0 <= i < forms.len() && #[trigger] forms@[i] != forms@[0]),
))]
pub(crate) fn select_source_form(forms: &[SourceForm]) -> SourceFormSelection {
    if forms.is_empty() {
        return SourceFormSelection::Missing;
    }
    let first = forms[0];
    let mut i = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= i <= forms.len(), first == forms@[0],
            forall|j:int| 0 <= j < i ==> #[trigger] forms@[j] == first,
        decreases forms.len() - i,
    ))]
    while i < forms.len() {
        if !forms[i].same(first) {
            return SourceFormSelection::Conflict;
        }
        i += 1;
    }
    SourceFormSelection::One(first)
}

impl TagCategory {
    pub(crate) const ALL: [Self; 7] = [
        Self::Subject,
        Self::Source,
        Self::Form,
        Self::Collection,
        Self::Status,
        Self::Background,
        Self::Contribution,
    ];

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ((self is Subject) || (self is Source) || (self is Form) || (self is Collection))))]
    pub(crate) fn is_editorial(self) -> bool {
        matches!(
            self,
            Self::Subject | Self::Source | Self::Form | Self::Collection
        )
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(value => ensures
        (self is Subject) ==> value == "subject",
        (self is Source) ==> value == "source",
        (self is Form) ==> value == "form",
        (self is Collection) ==> value == "collection",
        (self is Status) ==> value == "status",
        (self is Background) ==> value == "background",
        (self is Contribution) ==> value == "contribution",
    ))]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Source => "source",
            Self::Form => "form",
            Self::Collection => "collection",
            Self::Status => "status",
            Self::Background => "background",
            Self::Contribution => "contribution",
        }
    }
}

use std::cmp::Ordering;

/// A contributor with more accepted solutions ranks first. Canonical positive
/// decimal IDs sort numerically by length and then by their digits.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures
    a > b ==> order == Ordering::Less,
    a < b ==> order == Ordering::Greater,
    a == b && a_digits < b_digits ==> order == Ordering::Less,
    a == b && a_digits > b_digits ==> order == Ordering::Greater,
    a == b && a_digits == b_digits ==> order == digit_order,
))]
pub(crate) fn contributor_order(
    a: i64,
    b: i64,
    a_digits: usize,
    b_digits: usize,
    digit_order: Ordering,
) -> Ordering {
    match b.cmp(&a) {
        Ordering::Equal => match a_digits.cmp(&b_digits) {
            Ordering::Equal => digit_order,
            length => length,
        },
        score => score,
    }
}

#[cfg(verus_keep_ghost)]
verus! {
    pub(crate) open spec fn descending(input: Ordering) -> Ordering {
        match input {
            Ordering::Less => Ordering::Greater,
            Ordering::Equal => Ordering::Equal,
            Ordering::Greater => Ordering::Less,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures order == descending(input)))]
fn reverse_order(input: Ordering) -> Ordering {
    match input {
        Ordering::Less => Ordering::Greater,
        Ordering::Equal => Ordering::Equal,
        Ordering::Greater => Ordering::Less,
    }
}

/// Sort hot problems by votes, publication time and identifier, all descending.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures
    a > b ==> order == Ordering::Less,
    a < b ==> order == Ordering::Greater,
    a == b && times != Ordering::Equal ==> order == descending(times),
    a == b && times == Ordering::Equal ==> order == descending(ids),
))]
pub(crate) fn hot_order(a: u64, b: u64, times: Ordering, ids: Ordering) -> Ordering {
    match b.cmp(&a) {
        Ordering::Equal => match times {
            Ordering::Equal => reverse_order(ids),
            _ => reverse_order(times),
        },
        votes => votes,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(priority => ensures priority == (category && (key || alias))))]
pub(crate) fn prioritized_option(category: bool, key: bool, alias: bool) -> bool {
    category && (key || alias)
}

#[cfg_attr(verus_keep_ghost, verus_spec(subject => ensures subject == (current || registered_match)))]
pub(crate) fn subject_category(current: bool, registered_match: bool) -> bool {
    current || registered_match
}

#[cfg_attr(verus_keep_ghost, verus_spec(accept => ensures accept == (count == 2 && components && !extra)))]
pub(crate) fn repository_path(count: usize, components: bool, extra: bool) -> bool {
    count == 2 && components && !extra
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures matches == (category && key)))]
pub(crate) fn registered_tag(category: bool, key: bool) -> bool {
    category && key
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures matches == (english || chinese || slug)))]
pub(crate) fn matches_label(english: bool, chinese: bool, slug: bool) -> bool {
    english || chinese || slug
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (sha && verdict && repository)))]
pub(crate) fn credited_contribution(sha: bool, verdict: bool, repository: bool) -> bool {
    sha && verdict && repository
}

#[cfg_attr(verus_keep_ghost, verus_spec(roles => ensures
    roles.is_some() == unrecorded,
    roles matches Some((proof, solution)) ==> proof == "written-proof" && solution == "prior-solution",
))]
pub(crate) fn excluded_solution_roles(unrecorded: bool) -> Option<(&'static str, &'static str)> {
    if unrecorded {
        Some(("written-proof", "prior-solution"))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (roles || origin || authors || contribution)))]
pub(crate) fn public_literature(
    roles: bool,
    origin: bool,
    authors: bool,
    contribution: bool,
) -> bool {
    roles || origin || authors || contribution
}

#[cfg_attr(verus_keep_ghost, verus_spec(n => ensures n <= 96, n == length || (n == 96 && length > 96)))]
pub(crate) fn subject_stem_length(length: usize) -> usize {
    length.min(96)
}

/// Record a window before loading it so a failed source read cannot schedule a duplicate attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures
    start == (old(attempted).is_none() || (*old(attempted) matches Some(last) && last < window)),
    start ==> *attempted == Some(window), !start ==> *attempted == *old(attempted),
))]
pub(crate) fn claim_snapshot_window(attempted: &mut Option<i64>, window: i64) -> bool {
    if super::advances_window(*attempted, window) {
        *attempted = Some(window);
        true
    } else {
        false
    }
}

/// The more recent receipt is the representative. Public IDs break time ties in ascending order.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures
    dates == Ordering::Less ==> order == Ordering::Greater,
    dates == Ordering::Greater ==> order == Ordering::Less,
    dates == Ordering::Equal ==> order == ids,
))]
pub(crate) fn highlight_order(dates: Ordering, ids: Ordering) -> Ordering {
    match dates {
        Ordering::Equal => ids,
        _ => reverse_order(dates),
    }
}

pub(crate) struct Representatives {
    pub overall: bool,
    pub formalization: bool,
    pub open_resolution: bool,
}

/// In newest-first order, each author keeps the first entry in each applicable category.
#[cfg_attr(verus_keep_ghost, verus_spec(select => ensures
    select.overall == !has_overall,
    select.formalization == (!has_formalization && category is Formalization),
    select.open_resolution == (!has_resolution && category is OpenResolution),
))]
pub(crate) fn representatives(
    category: super::HonorCategory,
    has_overall: bool,
    has_formalization: bool,
    has_resolution: bool,
) -> Representatives {
    Representatives {
        overall: !has_overall,
        formalization: !has_formalization
            && matches!(category, super::HonorCategory::Formalization),
        open_resolution: !has_resolution
            && matches!(category, super::HonorCategory::OpenResolution),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures limit == 20))]
pub(crate) fn hot_limit() -> usize {
    20
}

/// Only recorded votes can use a partial ranking. A former finalist disappearing or
/// losing votes could promote a different, untouched row outside the previous top.
#[cfg_attr(verus_keep_ghost, verus_spec(safe => ensures safe == (
    old_count.is_none() || (current_count.is_some() && current_count.unwrap() >= old_count.unwrap())
)))]
pub(crate) fn vote_refresh_complete(old_count: Option<u64>, current_count: Option<u64>) -> bool {
    match (old_count, current_count) {
        (Some(previous), Some(current)) => current >= previous,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    rows@ == old(rows)@.take(if old(rows)@.len() <= 20 { old(rows)@.len() as int } else { 20 }),
))]
pub(crate) fn top_hot<T>(rows: &mut Vec<T>) {
    rows.truncate(hot_limit());
}

/// Each of the three leaderboard views publishes the first hundred rows of its own ordering.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    rows@ == old(rows)@.take(if old(rows)@.len() <= 100 { old(rows)@.len() as int } else { 100 }),
))]
pub(crate) fn top_contributors<T>(rows: &mut Vec<T>) {
    rows.truncate(100);
}

/// Initialization installs revision one. Equal content keeps its revision, including
/// at the integer ceiling. A real change must be able to advance the version.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next.is_none() <==> previous < 0 || (previous == i64::MAX && changed),
    previous == 0 ==> next == Some(1_i64),
    previous > 0 && !changed ==> next == Some(previous),
    0 < previous < i64::MAX && changed ==> next == Some((previous + 1) as i64),
))]
pub(crate) fn public_evidence_revision(previous: i64, changed: bool) -> Option<i64> {
    if previous < 0 {
        None
    } else if previous == 0 || changed {
        previous.checked_add(1)
    } else {
        Some(previous)
    }
}

/// Verify one short disclosure field after Unicode decoding at the HTTP boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (nonblank && clean && 1 <= length <= limit && !placeholder)
))]
pub(crate) fn inline_field(
    length: usize,
    limit: usize,
    nonblank: bool,
    clean: bool,
    placeholder: bool,
) -> bool {
    nonblank && clean && length > 0 && length <= limit && !placeholder
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid == (1 <= rows <= 32)))]
pub(crate) fn inline_roster(rows: usize) -> bool {
    (1..=32).contains(&rows)
}

/// Only a complete, current-window generation produced by managed writers is readable.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures ready == (
    0 < floor && floor <= revision && managed == revision && pending == 0 && window == current_window
)))]
pub(crate) fn honors_projection_ready(
    floor: i64,
    revision: i64,
    managed: i64,
    pending: i64,
    window: i64,
    current_window: i64,
) -> bool {
    floor > 0
        && floor <= revision
        && managed == revision
        && pending == 0
        && window == current_window
}
