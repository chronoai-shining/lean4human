//! Page coverage for a version whose leaf ranges are sorted by first page.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// The unseen suffix of an inclusive chapter range. Keep the cursor one page
/// beyond the covered prefix even when the last page equals u32::MAX.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Some) == (1 <= first <= last && cursor <= last),
    r matches Some((start, end)) ==> (
        start == (if first >= cursor { first as int } else { cursor as int })
        && end == last as int + 1 && 1 <= start < end
    ),
))]
pub(crate) fn uncovered(first: u32, last: u32, cursor: u64) -> Option<(u64, u64)> {
    if first == 0 || first > last || cursor > last as u64 {
        return None;
    }
    let start = if cursor > first as u64 {
        cursor
    } else {
        first as u64
    };
    Some((start, last as u64 + 1))
}

/// Pending and disputed rounds must never inherit approval from their leaves.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (same_revision && (verified || executing || completed)),
))]
pub(crate) fn approved(
    same_revision: bool,
    verified: bool,
    executing: bool,
    completed: bool,
) -> bool {
    same_revision && (verified || executing || completed)
}
