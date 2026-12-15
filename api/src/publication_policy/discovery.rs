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
