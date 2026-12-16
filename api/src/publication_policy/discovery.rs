//! Filtering is evaluated independently for each public record and each ready problem.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// One bit per group. Hits from different problem IDs must never be ORed together.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == ((requested & hit) == requested),
))]
pub(crate) fn covers(requested: u32, hit: u32) -> bool {
    requested & hit == requested
}

/// For a facet, remove only the selected dimension before checking each record.
#[cfg_attr(verus_keep_ghost, verus_spec(mask => ensures
    mask == (requested & !group),
))]
pub(crate) fn excluding(requested: u32, group: u32) -> u32 {
    requested & !group
}

#[cfg_attr(verus_keep_ghost, verus_spec(show => ensures
    show == (work_matches && (!requires_problem || has_matching_problem)),
))]
pub(crate) fn include(
    work_matches: bool,
    requires_problem: bool,
    has_matching_problem: bool,
) -> bool {
    work_matches && (!requires_problem || has_matching_problem)
}

/// A supplement cannot make its own record public.
#[cfg_attr(verus_keep_ghost, verus_spec(show => ensures
    show == (same_work && (if tree { same_tree && same_revision } else { same_round })),
))]
pub(crate) fn attached(
    same_work: bool,
    tree: bool,
    same_tree: bool,
    same_revision: bool,
    same_round: bool,
) -> bool {
    same_work
        && if tree {
            same_tree && same_revision
        } else {
            same_round
        }
}

#[derive(Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, Eq, PartialEq, Ord, PartialOrd))]
pub(crate) enum Match {
    Primary,
    Related,
    Citation,
    Text,
    All,
}

#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures
    (kind is Some) == (!query || primary || related || citation || (!identifier && text)),
    kind matches Some(k) ==> (
        (k is All) == !query &&
        (k is Primary) == (query && primary) &&
        (k is Related) == (query && !primary && related) &&
        (k is Citation) == (query && !primary && !related && identifier && citation) &&
        (k is Text) == (query && !primary && !related && !identifier && (text || citation))
    ),
))]
pub(crate) fn classify(
    query: bool,
    identifier: bool,
    primary: bool,
    related: bool,
    citation: bool,
    text: bool,
) -> Option<Match> {
    if !query {
        Some(Match::All)
    } else if primary {
        Some(Match::Primary)
    } else if related {
        Some(Match::Related)
    } else if identifier && citation {
        Some(Match::Citation)
    } else if !identifier && (text || citation) {
        Some(Match::Text)
    } else {
        None
    }
}

/// Increment once for each new work in the per-option set.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures
    (count is Some) == (!new_work || prior < usize::MAX),
    count matches Some(n) ==> n == prior as int + (if new_work { 1int } else { 0int }),
))]
pub(crate) fn count_work(prior: usize, new_work: bool) -> Option<usize> {
    if new_work {
        prior.checked_add(1)
    } else {
        Some(prior)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == ((!lower && !upper) || (known && (!lower || after_start) && (!upper || before_end))),
))]
pub(crate) fn date_matches(
    known: bool,
    lower: bool,
    upper: bool,
    after_start: bool,
    before_end: bool,
) -> bool {
    (!lower && !upper) || (known && (!lower || after_start) && (!upper || before_end))
}

/// Replaying an edit that already holds is harmless. Other writes require
/// the exact snapshot that the reader edited, including after cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    (next is Some) == (!changed || (expected == current && current < i64::MAX)),
    next matches Some(v) ==> v == current as int + (if changed { 1int } else { 0int }),
))]
pub(crate) fn follow_version(current: i64, expected: i64, changed: bool) -> Option<i64> {
    if !changed {
        Some(current)
    } else if current != expected {
        None
    } else {
        current.checked_add(1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(advance => ensures
    advance == (visible && newer),
))]
pub(crate) fn advance_read(visible: bool, newer: bool) -> bool {
    visible && newer
}

/// A status set and the most recent receipt suffice only for these queries.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures
    usable == (progress && supported_filters && status_facets_only),
))]
pub(crate) fn progress_view(
    progress: bool,
    supported_filters: bool,
    status_facets_only: bool,
) -> bool {
    progress && supported_filters && status_facets_only
}

/// Fixed-width YYYYMMDD values sort newest first. Zero denotes an unknown day.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures
    key as int + day as int == u32::MAX as int,
    (key == u32::MAX) == (day == 0),
))]
pub(crate) fn reverse_day(day: u32) -> u32 {
    u32::MAX - day
}

/// A receipt with a problem scope must name this problem, even for a shared target.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allowed == (same_target && (!scoped || same_problem)),
))]
pub(crate) fn decision_binding(same_target: bool, scoped: bool, same_problem: bool) -> bool {
    same_target && (!scoped || same_problem)
}

/// An event cannot be inferred from a status tag or an unrelated receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(show => ensures
    show == (verified && same_verdict && (proved || disproved)),
))]
pub(crate) fn decision_event(
    verified: bool,
    same_verdict: bool,
    proved: bool,
    disproved: bool,
) -> bool {
    verified && same_verdict && (proved || disproved)
}

/// Unknown dates stay out of daily results. An unfiltered list may show them.
#[cfg_attr(verus_keep_ghost, verus_spec(show => ensures
    show == (selected_kind && (!daily || (known && same_day))),
))]
pub(crate) fn event_visible(selected_kind: bool, daily: bool, known: bool, same_day: bool) -> bool {
    selected_kind && (!daily || (known && same_day))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!explicit || (matches && known)),
))]
pub(crate) fn source_scope(explicit: bool, matches: bool, known: bool) -> bool {
    !explicit || (matches && known)
}

/// The normalized phrase cannot start or end inside an adjacent word.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!word_before && !word_after),
))]
pub(crate) fn whole_word(word_before: bool, word_after: bool) -> bool {
    !word_before && !word_after
}

/// Only a work-ID ordered list can be sliced before hydration. Any requested
/// facet must be fully covered by the separately checked supplement records.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (id_order && supplement_facets && !text),
))]
pub(crate) fn key_page(id_order: bool, supplement_facets: bool, text: bool) -> bool {
    id_order && supplement_facets && !text
}

/// The ordered key page and supplement candidates are disjoint. Recompute
/// if any counted work stopped matching between the two reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is Some) == (expected == visible && visible <= matching &&
        total as int + matching as int - visible as int <= u64::MAX),
    result matches Some(n) ==> n as int == total as int + matching as int - visible as int,
))]
pub(crate) fn page_total(total: u64, expected: u64, visible: u64, matching: u64) -> Option<u64> {
    if expected != visible || visible > matching {
        None
    } else {
        total.checked_add(matching - visible)
    }
}
